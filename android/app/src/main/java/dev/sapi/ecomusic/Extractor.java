package dev.sapi.ecomusic;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.SystemClock;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import java.io.IOException;
import java.net.URI;
import java.net.URLDecoder;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import okhttp3.Request;
import okhttp3.Response;
import org.json.JSONArray;
import org.json.JSONObject;
import org.schabi.newpipe.extractor.InfoItem;
import org.schabi.newpipe.extractor.Page;
import org.schabi.newpipe.extractor.ServiceList;
import org.schabi.newpipe.extractor.StreamingService;
import org.schabi.newpipe.extractor.playlist.PlaylistInfo;
import org.schabi.newpipe.extractor.search.SearchInfo;
import org.schabi.newpipe.extractor.stream.AudioStream;
import org.schabi.newpipe.extractor.stream.DeliveryMethod;
import org.schabi.newpipe.extractor.stream.StreamInfo;
import org.schabi.newpipe.extractor.stream.StreamInfoItem;

public final class Extractor {
    public static final int PAGE_SIZE = 100;
    private static final String SPOTIFY_PATHFINDER_URL = "https://api-partner.spotify.com/pathfinder/v2/query";
    private static final String SPOTIFY_FETCH_PLAYLIST_HASH =
        "73a3b3470804983e4d55d83cd6cc99715019228fd999d51429cc69473a18789d";
    private static final String BROWSER_UA =
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    public static final class Track {
        public final String title;
        public final String url; // https://..., eco-search://..., content://..., file://...
        public final String artist;
        public final String searchTitle;
        public final int expectedDurationSecs;
        public final String thumbnailUrl;

        public Track(String t, String u) {
            this(t, u, "", "", 0, deriveThumb(u));
        }

        public Track(String title, String url, String artist, String searchTitle, int expectedDurationSecs, String thumbnailUrl) {
            this.title = title == null ? "" : title;
            this.url = url == null ? "" : url;
            this.artist = artist == null ? "" : artist;
            this.searchTitle = searchTitle == null ? "" : searchTitle;
            this.expectedDurationSecs = Math.max(0, expectedDurationSecs);
            this.thumbnailUrl = thumbnailUrl;
        }

        public static Track fromSearch(String artist, String songTitle, String display, int durSecs, String thumb) {
            String a = artist == null ? "" : artist.trim();
            String t = songTitle == null ? "" : songTitle.trim();
            String uri = "eco-search://track?a=" + enc(a) + "&t=" + enc(t) + "&d=" + Math.max(0, durSecs);
            return new Track(display, uri, a, t, durSecs, thumb);
        }

        private static String deriveThumb(String u) {
            try {
                return Urls.thumbnail(Urls.videoId(u));
            } catch (Exception ignored) {
                return null;
            }
        }

        @Override public String toString() { return title; }
    }

    public static final class Playlist {
        public final String title;
        public final List<Track> tracks;
        Playlist(String t, List<Track> list) { title = t; tracks = list; }
    }

    public enum CursorKind { YOUTUBE_PLAYLIST, SPOTIFY_PLAYLIST, BUFFERED }

    public static final class PageCursor {
        public final CursorKind kind;
        public final String sourceUrl;
        public final Page ytNextPage;
        public final String spotifyId;
        public final String spotifyToken;
        public final int spotifyNextOffset;
        public final int totalHint;
        public final List<Track> buffered;

        private PageCursor(CursorKind kind, String sourceUrl, Page ytNextPage,
                           String spotifyId, String spotifyToken, int spotifyNextOffset,
                           int totalHint, List<Track> buffered) {
            this.kind = kind;
            this.sourceUrl = sourceUrl;
            this.ytNextPage = ytNextPage;
            this.spotifyId = spotifyId;
            this.spotifyToken = spotifyToken;
            this.spotifyNextOffset = spotifyNextOffset;
            this.totalHint = totalHint;
            this.buffered = buffered;
        }

        static PageCursor forYoutube(String url, Page nextPage, List<Track> overflow) {
            return new PageCursor(CursorKind.YOUTUBE_PLAYLIST, url, nextPage, null, null, 0, -1, overflow);
        }

        static PageCursor forSpotify(String id, String token, int nextOffset, int totalHint) {
            return new PageCursor(CursorKind.SPOTIFY_PLAYLIST, null, null, id, token, nextOffset, totalHint, null);
        }

        static PageCursor forBuffered(List<Track> remaining, int totalHint) {
            return new PageCursor(CursorKind.BUFFERED, null, null, null, null, 0, totalHint, remaining);
        }
    }

    public static final class LoadedSource {
        public final String title;
        public final String canonicalUrl;
        public final List<Track> tracks;
        public final boolean isSingleTrack;
        public final PageCursor nextCursor;
        public final int totalHint; // -1 if unknown

        public LoadedSource(String title, String canonicalUrl, List<Track> tracks,
                            boolean isSingleTrack, PageCursor nextCursor, int totalHint) {
            this.title = title;
            this.canonicalUrl = canonicalUrl;
            this.tracks = tracks;
            this.isSingleTrack = isSingleTrack;
            this.nextCursor = nextCursor;
            this.totalHint = totalHint;
        }
    }

    public static final class LoadedPage {
        public final List<Track> tracks;
        public final PageCursor nextCursor;
        public final int totalHint;

        public LoadedPage(List<Track> tracks, PageCursor nextCursor, int totalHint) {
            this.tracks = tracks;
            this.nextCursor = nextCursor;
            this.totalHint = totalHint;
        }
    }

    // Store only three short-lived URLs, never full StreamInfo trees or audio files.
    private static final Map<String, Entry> CACHE = new LinkedHashMap<String, Entry>(4, .75f, true) {
        @Override protected boolean removeEldestEntry(Map.Entry<String, Extractor.Entry> e) { return size() > 3; }
    };

    private static final class Entry {
        final Uri uri;
        final long created = SystemClock.elapsedRealtime();
        Entry(Uri value) { uri = value; }
    }

    public static Playlist playlist(String value) throws Exception {
        String url = Urls.playlist(value);
        PlaylistInfo info = PlaylistInfo.getInfo(ServiceList.YouTube, url);
        List<Track> tracks = new ArrayList<>();
        appendYoutube(tracks, info.getRelatedItems());
        Page page = info.getNextPage();
        while (Page.isValid(page)) {
            if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
            var more = PlaylistInfo.getMoreItems(ServiceList.YouTube, url, page);
            appendYoutube(tracks, more.getItems());
            page = more.getNextPage();
        }
        if (tracks.isEmpty()) throw new IOException("No playable tracks found.");
        return new Playlist(info.getName(), tracks);
    }

    public static LoadedSource loadSource(Context ctx, String rawInput) throws Exception {
        SetExpr expr = SetExpr.parse(rawInput);
        if (!expr.isCompound()) {
            return loadSingle(ctx, expr.parsed);
        }
        String canonical = expr.canonical();
        Evaluated eval = evalSetExpr(ctx, expr);
        return buildBufferedSource(eval.title, canonical, eval.tracks, false);
    }

    public static LoadedPage loadNextPage(PageCursor cursor) throws Exception {
        if (cursor == null) return new LoadedPage(Collections.emptyList(), null, -1);
        if (Thread.currentThread().isInterrupted()) throw new InterruptedException();

        switch (cursor.kind) {
            case BUFFERED: {
                List<Track> rem = cursor.buffered;
                if (rem == null || rem.isEmpty()) return new LoadedPage(Collections.emptyList(), null, cursor.totalHint);
                int n = Math.min(PAGE_SIZE, rem.size());
                List<Track> page = new ArrayList<>(rem.subList(0, n));
                List<Track> tail = n < rem.size() ? new ArrayList<>(rem.subList(n, rem.size())) : null;
                PageCursor next = (tail != null && !tail.isEmpty()) ? PageCursor.forBuffered(tail, cursor.totalHint) : null;
                return new LoadedPage(page, next, cursor.totalHint);
            }
            case YOUTUBE_PLAYLIST: {
                List<Track> collected = new ArrayList<>();
                if (cursor.buffered != null) collected.addAll(cursor.buffered);
                Page nextPage = cursor.ytNextPage;
                while (collected.size() < PAGE_SIZE && Page.isValid(nextPage)) {
                    if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                    var more = PlaylistInfo.getMoreItems(ServiceList.YouTube, cursor.sourceUrl, nextPage);
                    appendYoutube(collected, more.getItems());
                    nextPage = more.getNextPage();
                }
                List<Track> page;
                List<Track> overflow = null;
                if (collected.size() > PAGE_SIZE) {
                    page = new ArrayList<>(collected.subList(0, PAGE_SIZE));
                    overflow = new ArrayList<>(collected.subList(PAGE_SIZE, collected.size()));
                } else {
                    page = collected;
                }
                PageCursor next = ((overflow != null && !overflow.isEmpty()) || Page.isValid(nextPage))
                    ? PageCursor.forYoutube(cursor.sourceUrl, nextPage, overflow) : null;
                return new LoadedPage(page, next, -1);
            }
            case SPOTIFY_PLAYLIST: {
                String token = cursor.spotifyToken;
                SpotifyPage sp;
                try {
                    sp = fetchSpotifyPlaylistPage(cursor.spotifyId, token, cursor.spotifyNextOffset, PAGE_SIZE);
                } catch (Exception firstErr) {
                    if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                    String html = fetchPublicHtml("https://open.spotify.com/embed/playlist/" + cursor.spotifyId);
                    JSONObject nextData = extractSpotifyNextData(html);
                    String refreshed = optPointerString(nextData, "props", "pageProps", "state", "settings", "session", "accessToken");
                    if (refreshed == null || refreshed.isEmpty()) throw firstErr;
                    token = refreshed;
                    sp = fetchSpotifyPlaylistPage(cursor.spotifyId, token, cursor.spotifyNextOffset, PAGE_SIZE);
                }
                int total = sp.totalCount >= 0 ? sp.totalCount : cursor.totalHint;
                int advanced = cursor.spotifyNextOffset + sp.rawLen;
                boolean hasMore = sp.rawLen > 0 && (total < 0 || advanced < total);
                PageCursor next = hasMore ? PageCursor.forSpotify(cursor.spotifyId, token, advanced, total) : null;
                return new LoadedPage(sp.tracks, next, total);
            }
            default:
                return new LoadedPage(Collections.emptyList(), null, -1);
        }
    }

    private static final class Evaluated {
        final String title;
        final List<Track> tracks;
        Evaluated(String t, List<Track> tr) { title = t; tracks = tr; }
    }

    private static Evaluated evalSetExpr(Context ctx, SetExpr expr) throws Exception {
        if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
        if (expr.op == SetExpr.Op.ATOM) {
            LoadedSource first = loadSingle(ctx, expr.parsed);
            List<Track> all = new ArrayList<>(first.tracks);
            PageCursor c = first.nextCursor;
            while (c != null) {
                if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                LoadedPage p = loadNextPage(c);
                all.addAll(p.tracks);
                c = p.nextCursor;
            }
            return new Evaluated(first.title, all);
        }
        Evaluated left = evalSetExpr(ctx, expr.left);
        Evaluated right = evalSetExpr(ctx, expr.right);
        List<Track> combined;
        String sym;
        switch (expr.op) {
            case UNION: sym = "|"; combined = SetExpr.evalUnion(left.tracks, right.tracks); break;
            case INTERSECT: sym = "&"; combined = SetExpr.evalIntersect(left.tracks, right.tracks); break;
            case DIFF: sym = "-"; combined = SetExpr.evalDiff(left.tracks, right.tracks); break;
            case XOR: sym = "^"; combined = SetExpr.evalXor(left.tracks, right.tracks); break;
            default: sym = "|"; combined = left.tracks; break;
        }
        return new Evaluated("(" + left.title + " " + sym + " " + right.title + ")", combined);
    }

    private static LoadedSource loadSingle(Context ctx, Urls.ParsedInput input) throws Exception {
        switch (input.kind) {
            case YOUTUBE_TRACK: {
                String title = input.id;
                try {
                    StreamInfo info = StreamInfo.getInfo(ServiceList.YouTube, input.canonical);
                    if (info.getName() != null && !info.getName().isEmpty()) title = info.getName();
                } catch (Exception ignored) { }
                Track t = new Track(title, input.canonical);
                return new LoadedSource(title, input.canonical, Collections.singletonList(t), true, null, 1);
            }
            case YOUTUBE_PLAYLIST: {
                PlaylistInfo info = PlaylistInfo.getInfo(ServiceList.YouTube, input.canonical);
                List<Track> collected = new ArrayList<>();
                appendYoutube(collected, info.getRelatedItems());
                Page nextPage = info.getNextPage();
                while (collected.size() < PAGE_SIZE && Page.isValid(nextPage)) {
                    if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                    var more = PlaylistInfo.getMoreItems(ServiceList.YouTube, input.canonical, nextPage);
                    appendYoutube(collected, more.getItems());
                    nextPage = more.getNextPage();
                }
                if (collected.isEmpty()) throw new IOException("No playable tracks found.");
                List<Track> page;
                List<Track> overflow = null;
                if (collected.size() > PAGE_SIZE) {
                    page = new ArrayList<>(collected.subList(0, PAGE_SIZE));
                    overflow = new ArrayList<>(collected.subList(PAGE_SIZE, collected.size()));
                } else {
                    page = collected;
                }
                PageCursor next = ((overflow != null && !overflow.isEmpty()) || Page.isValid(nextPage))
                    ? PageCursor.forYoutube(input.canonical, nextPage, overflow) : null;
                String name = info.getName() == null || info.getName().isEmpty() ? "YouTube Playlist" : info.getName();
                return new LoadedSource(name, input.canonical, page, false, next, -1);
            }
            case SPOTIFY_TRACK:
            case SPOTIFY_ALBUM:
            case SPOTIFY_PLAYLIST:
                return loadSpotify(input);
            case APPLE_MUSIC_TRACK:
            case APPLE_MUSIC_COLLECTION:
                return loadAppleMusic(input);
            case REMOTE_AUDIO:
                return loadRemote(input);
            case LOCAL_URI:
                return loadLocalUri(ctx, input.canonical);
            default:
                throw new IOException("Unsupported input");
        }
    }

    private static LoadedSource buildBufferedSource(String title, String canonical, List<Track> all, boolean isSingle) {
        int total = all.size();
        if (total <= PAGE_SIZE) {
            return new LoadedSource(title, canonical, all, isSingle, null, total);
        }
        List<Track> first = new ArrayList<>(all.subList(0, PAGE_SIZE));
        List<Track> rem = new ArrayList<>(all.subList(PAGE_SIZE, total));
        return new LoadedSource(title, canonical, first, isSingle, PageCursor.forBuffered(rem, total), total);
    }

    // ---- Spotify (Public Embed + Unlimited Pathfinder Playlist Pagination) ----

    private static final class SpotifyPage {
        final String title;
        final List<Track> tracks;
        final int rawLen;
        final int totalCount;
        SpotifyPage(String title, List<Track> tracks, int rawLen, int totalCount) {
            this.title = title; this.tracks = tracks; this.rawLen = rawLen; this.totalCount = totalCount;
        }
    }

    private static LoadedSource loadSpotify(Urls.ParsedInput input) throws Exception {
        String k = input.kind == Urls.InputKind.SPOTIFY_TRACK ? "track"
            : (input.kind == Urls.InputKind.SPOTIFY_ALBUM ? "album" : "playlist");
        String html = fetchPublicHtml("https://open.spotify.com/embed/" + k + "/" + input.id);
        JSONObject root = extractSpotifyNextData(html);

        if (input.kind == Urls.InputKind.SPOTIFY_PLAYLIST) {
            String token = optPointerString(root, "props", "pageProps", "state", "settings", "session", "accessToken");
            if (token != null && !token.isEmpty()) {
                try {
                    SpotifyPage sp = fetchSpotifyPlaylistPage(input.id, token, 0, PAGE_SIZE);
                    if (!sp.tracks.isEmpty()) {
                        boolean hasMore = sp.rawLen > 0 && (sp.totalCount < 0 || sp.rawLen < sp.totalCount);
                        PageCursor next = hasMore ? PageCursor.forSpotify(input.id, token, sp.rawLen, sp.totalCount) : null;
                        String title = sp.title != null && !sp.title.isEmpty() ? sp.title : "Spotify Playlist";
                        return new LoadedSource(title, input.canonical, sp.tracks, false, next, sp.totalCount);
                    }
                } catch (Exception ignored) {
                    // Fallback to embed trackList below
                }
            }
        }

        JSONObject entity = optPointerObj(root, "props", "pageProps", "state", "data", "entity");
        if (entity == null) throw new IOException("Spotify metadata unavailable");
        String title = entity.optString("name", "Spotify");
        if (title.isEmpty()) title = "Spotify";
        String cover = null;
        JSONArray sources = optPointerArr(entity, "coverArt", "sources");
        if (sources == null) sources = optPointerArr(entity, "visualIdentity", "image");
        if (sources != null && sources.length() > 0) {
            String u = sources.optJSONObject(0) != null ? sources.optJSONObject(0).optString("url", "") : "";
            if (Urls.isSafeHttpsUrl(u)) cover = u;
        }

        List<Track> tracks = new ArrayList<>();
        JSONArray trackList = entity.optJSONArray("trackList");
        if (trackList != null && trackList.length() > 0) {
            for (int i = 0; i < trackList.length(); i++) {
                JSONObject item = trackList.optJSONObject(i);
                if (item == null) continue;
                String tName = item.optString("title", "").trim();
                if (tName.isEmpty() || isUnavailableTitle(tName)) continue;
                String artist = item.optString("subtitle", "").trim();
                int dur = (int) ((item.optLong("duration", 0) + 500) / 1000);
                String display = artist.isEmpty() ? tName : (artist + " - " + tName);
                tracks.add(Track.fromSearch(artist, tName, display, dur, cover));
            }
        } else {
            StringBuilder artists = new StringBuilder();
            JSONArray aArr = entity.optJSONArray("artists");
            if (aArr != null) {
                for (int i = 0; i < aArr.length(); i++) {
                    JSONObject a = aArr.optJSONObject(i);
                    String n = a != null ? a.optString("name", "").trim() : "";
                    if (!n.isEmpty()) {
                        if (artists.length() > 0) artists.append(", ");
                        artists.append(n);
                    }
                }
            }
            int dur = (int) ((entity.optLong("duration", 0) + 500) / 1000);
            String artist = artists.toString();
            String display = artist.isEmpty() ? title : (artist + " - " + title);
            tracks.add(Track.fromSearch(artist, title, display, dur, cover));
        }
        if (tracks.isEmpty()) throw new IOException("No Spotify tracks found");
        return buildBufferedSource(title, input.canonical, tracks, input.isSingleTrack());
    }

    private static SpotifyPage fetchSpotifyPlaylistPage(String playlistId, String token, int offset, int limit) throws Exception {
        JSONObject variables = new JSONObject()
            .put("uri", "spotify:playlist:" + playlistId)
            .put("offset", offset)
            .put("limit", limit)
            .put("enableWatchFeedEntrypoint", false);
        JSONObject extensions = new JSONObject().put("persistedQuery",
            new JSONObject().put("version", 1).put("sha256Hash", SPOTIFY_FETCH_PLAYLIST_HASH));
        String url = SPOTIFY_PATHFINDER_URL
            + "?operationName=fetchPlaylist"
            + "&variables=" + enc(variables.toString())
            + "&extensions=" + enc(extensions.toString());

        Request req = new Request.Builder()
            .url(url)
            .header("Authorization", "Bearer " + token)
            .header("Accept", "application/json")
            .header("User-Agent", BROWSER_UA)
            .build();
        try (Response res = EcoApp.httpClient().newCall(req).execute()) {
            if (!res.isSuccessful() || res.body() == null) throw new IOException("Spotify API HTTP " + res.code());
            JSONObject root = new JSONObject(res.body().string());
            JSONObject pl = optPointerObj(root, "data", "playlistV2");
            if (pl == null) throw new IOException("Spotify playlist missing");
            String title = pl.optString("name", "");
            JSONObject content = pl.optJSONObject("content");
            int totalCount = content != null ? content.optInt("totalCount", -1) : -1;
            JSONArray items = content != null ? content.optJSONArray("items") : null;
            List<Track> tracks = new ArrayList<>();
            int rawLen = items == null ? 0 : items.length();
            if (items != null) {
                for (int i = 0; i < items.length(); i++) {
                    JSONObject item = items.optJSONObject(i);
                    JSONObject data = optPointerObj(item, "itemV2", "data");
                    if (data == null) continue;
                    String tName = data.optString("name", "").trim();
                    if (tName.isEmpty() || isUnavailableTitle(tName)) continue;
                    StringBuilder artists = new StringBuilder();
                    JSONArray aItems = optPointerArr(data, "artists", "items");
                    if (aItems != null) {
                        for (int j = 0; j < aItems.length(); j++) {
                            String an = optPointerString(aItems.optJSONObject(j), "profile", "name");
                            if (an != null && !an.trim().isEmpty()) {
                                if (artists.length() > 0) artists.append(", ");
                                artists.append(an.trim());
                            }
                        }
                    }
                    long durMs = 0;
                    JSONObject td = data.optJSONObject("trackDuration");
                    if (td != null) durMs = td.optLong("totalMilliseconds", 0);
                    int dur = (int) ((durMs + 500) / 1000);
                    String cover = null;
                    JSONArray srcs = optPointerArr(data, "albumOfTrack", "coverArt", "sources");
                    if (srcs != null && srcs.length() > 0) {
                        String u = srcs.optJSONObject(0) != null ? srcs.optJSONObject(0).optString("url", "") : "";
                        if (Urls.isSafeHttpsUrl(u)) cover = u;
                    }
                    String artist = artists.toString();
                    String display = artist.isEmpty() ? tName : (artist + " - " + tName);
                    tracks.add(Track.fromSearch(artist, tName, display, dur, cover));
                }
            }
            return new SpotifyPage(title, tracks, rawLen, totalCount);
        }
    }

    private static JSONObject extractSpotifyNextData(String html) throws Exception {
        String marker = "<script id=\"__NEXT_DATA__\"";
        int idx = html.indexOf(marker);
        if (idx < 0) throw new IOException("Spotify __NEXT_DATA__ missing");
        int start = html.indexOf('>', idx);
        if (start < 0) throw new IOException("Spotify __NEXT_DATA__ malformed");
        int end = html.indexOf("</script>", start + 1);
        if (end < 0) throw new IOException("Spotify __NEXT_DATA__ unclosed");
        return new JSONObject(html.substring(start + 1, end));
    }

    // ---- Apple Music (JSON-LD public metadata) ----

    private static LoadedSource loadAppleMusic(Urls.ParsedInput input) throws Exception {
        String html = fetchPublicHtml(input.canonical);
        Pattern p = Pattern.compile("<script[^>]*type=[\"']application/ld\\+json[\"'][^>]*>(.*?)</script>", Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
        Matcher m = p.matcher(html);
        String title = "Apple Music";
        List<Track> tracks = new ArrayList<>();
        while (m.find()) {
            String jsonStr = m.group(1);
            if (jsonStr == null) continue;
            try {
                JSONObject obj = new JSONObject(jsonStr.trim());
                String type = obj.optString("@type", "");
                if (!("MusicAlbum".equals(type) || "MusicPlaylist".equals(type) || "MusicRecording".equals(type))) continue;
                String name = obj.optString("name", "").trim();
                if (!name.isEmpty()) title = name;
                String cover = obj.optString("image", "");
                if (!Urls.isSafeHttpsUrl(cover)) cover = null;
                String defaultArtist = extractLdArtist(obj);
                JSONArray arr = obj.optJSONArray("track");
                if (arr != null && arr.length() > 0) {
                    for (int i = 0; i < arr.length(); i++) {
                        JSONObject t = arr.optJSONObject(i);
                        if (t == null) continue;
                        if (input.songId != null) {
                            String tu = t.optString("url", "");
                            if (!tu.isEmpty() && !tu.contains(input.songId)) continue;
                        }
                        String tn = t.optString("name", "").trim();
                        if (tn.isEmpty() || isUnavailableTitle(tn)) continue;
                        String ar = extractLdArtist(t);
                        if (ar.isEmpty()) ar = defaultArtist;
                        String disp = ar.isEmpty() ? tn : (ar + " - " + tn);
                        tracks.add(Track.fromSearch(ar, tn, disp, parseIsoDuration(t.optString("duration", "")), cover));
                    }
                } else if ("MusicRecording".equals(type) && !name.isEmpty()) {
                    String disp = defaultArtist.isEmpty() ? name : (defaultArtist + " - " + name);
                    tracks.add(Track.fromSearch(defaultArtist, name, disp, parseIsoDuration(obj.optString("duration", "")), cover));
                }
            } catch (Exception ignored) { }
        }
        if (tracks.isEmpty()) throw new IOException("No Apple Music tracks found");
        return buildBufferedSource(title, input.canonical, tracks, input.isSingleTrack());
    }

    private static String extractLdArtist(JSONObject obj) {
        Object ba = obj.opt("byArtist");
        if (ba instanceof JSONObject) return ((JSONObject) ba).optString("name", "").trim();
        if (ba instanceof JSONArray) {
            JSONArray a = (JSONArray) ba;
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < a.length(); i++) {
                JSONObject o = a.optJSONObject(i);
                String n = o != null ? o.optString("name", "").trim() : "";
                if (!n.isEmpty()) {
                    if (sb.length() > 0) sb.append(", ");
                    sb.append(n);
                }
            }
            return sb.toString();
        }
        return "";
    }

    private static int parseIsoDuration(String iso) {
        if (iso == null || !iso.startsWith("PT")) return 0;
        int secs = 0;
        Matcher m = Pattern.compile("(\\d+)([HMS])").matcher(iso);
        while (m.find()) {
            int v = Integer.parseInt(m.group(1));
            String u = m.group(2);
            if ("H".equals(u)) secs += v * 3600;
            else if ("M".equals(u)) secs += v * 60;
            else secs += v;
        }
        return secs;
    }

    // ---- SoundCloud / Bandcamp / Remote HTTPS ----

    private static LoadedSource loadRemote(Urls.ParsedInput input) throws Exception {
        StreamingService svc = serviceForUrl(input.canonical);
        if (svc != null) {
            if (!input.likelySingle) {
                try {
                    PlaylistInfo info = PlaylistInfo.getInfo(svc, input.canonical);
                    List<Track> all = new ArrayList<>();
                    for (StreamInfoItem item : info.getRelatedItems()) {
                        if (isUnavailableTitle(item.getName())) continue;
                        String thumb = item.getThumbnails().isEmpty() ? null : item.getThumbnails().get(0).getUrl();
                        all.add(new Track(item.getName(), item.getUrl(), "", "", (int) Math.max(0, item.getDuration()), thumb));
                    }
                    if (!all.isEmpty()) {
                        return buildBufferedSource(info.getName(), input.canonical, all, false);
                    }
                } catch (Exception ignored) { }
            }
            StreamInfo s = StreamInfo.getInfo(svc, input.canonical);
            String title = s.getName() != null && !s.getName().isEmpty() ? s.getName() : input.canonical;
            String thumb = s.getThumbnails().isEmpty() ? null : s.getThumbnails().get(0).getUrl();
            Track t = new Track(title, input.canonical, "", "", (int) Math.max(0, s.getDuration()), thumb);
            return new LoadedSource(title, input.canonical, Collections.singletonList(t), true, null, 1);
        }
        throw new IOException("Unsupported remote site on Android");
    }

    private static StreamingService serviceForUrl(String url) {
        String lower = url.toLowerCase(Locale.ROOT);
        if (lower.contains("soundcloud.com")) return ServiceList.SoundCloud;
        if (lower.contains("bandcamp.com")) return ServiceList.Bandcamp;
        if (lower.contains("youtube.com") || lower.contains("youtu.be")) return ServiceList.YouTube;
        return null;
    }

    // ---- Android Local Files & Folders (SAF content:// / file://) ----

    private static LoadedSource loadLocalUri(Context ctx, String uriStr) throws Exception {
        if (ctx == null) throw new IOException("Context required for local files");
        Uri uri = Uri.parse(uriStr);
        ContentResolver cr = ctx.getContentResolver();

        if ("content".equals(uri.getScheme()) && uriStr.contains("/tree/") && !uriStr.contains("/document/")) {
            String rootDocId = DocumentsContract.getTreeDocumentId(uri);
            List<Track> tracks = new ArrayList<>();
            Deque<String> stack = new ArrayDeque<>();
            stack.push(rootDocId);
            while (!stack.isEmpty()) {
                if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                String parentId = stack.pop();
                Uri childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(uri, parentId);
                try (Cursor c = cr.query(childrenUri, new String[]{
                    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                    DocumentsContract.Document.COLUMN_MIME_TYPE
                }, null, null, null)) {
                    if (c == null) continue;
                    while (c.moveToNext()) {
                        String docId = c.getString(0);
                        String name = c.getString(1);
                        String mime = c.getString(2);
                        if (DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) {
                            stack.push(docId);
                        } else if ((mime != null && mime.startsWith("audio/")) || Urls.isAudioFileName(name)) {
                            Uri docUri = DocumentsContract.buildDocumentUriUsingTree(uri, docId);
                            tracks.add(new Track(stripExt(name), docUri.toString(), "", "", 0, null));
                        }
                    }
                }
            }
            tracks.sort(Comparator.comparing(t -> t.title.toLowerCase(Locale.ROOT)));
            if (tracks.isEmpty()) throw new IOException("No audio files in folder");
            String dirName = rootDocId;
            int slash = Math.max(dirName.lastIndexOf('/'), dirName.lastIndexOf(':'));
            if (slash >= 0 && slash + 1 < dirName.length()) dirName = dirName.substring(slash + 1);
            return buildBufferedSource(dirName, uriStr, tracks, false);
        }

        // Single local audio file
        String name = "Local Audio";
        try (Cursor c = cr.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) {
                name = stripExt(c.getString(0));
            }
        } catch (Exception ignored) { }
        Track t = new Track(name, uriStr, "", "", 0, null);
        return new LoadedSource(name, uriStr, Collections.singletonList(t), true, null, 1);
    }

    private static String stripExt(String name) {
        if (name == null || name.isEmpty()) return "Audio";
        int dot = name.lastIndexOf('.');
        return dot > 0 ? name.substring(0, dot) : name;
    }

    // ---- Stream Resolution & Smart YouTube Candidate Scoring ----

    public static boolean isUnavailableTitle(String title) {
        if (title == null) return false;
        String t = title.trim();
        if (t.isEmpty()) return false;
        if (t.startsWith("[") && t.endsWith("]") && t.length() >= 2) {
            t = t.substring(1, t.length() - 1).trim();
        }
        String lower = t.toLowerCase(Locale.ROOT);
        return lower.equals("deleted video")
            || lower.equals("private video")
            || lower.equals("unavailable video")
            || t.equals("削除された動画")
            || t.equals("非公開動画")
            || t.equals("利用できない動画");
    }

    private static void appendYoutube(List<Track> out, List<StreamInfoItem> items) {
        for (StreamInfoItem item : items) {
            if (isUnavailableTitle(item.getName())) continue;
            try {
                out.add(new Track(item.getName(), Urls.track(item.getUrl())));
            } catch (IllegalArgumentException ignored) { }
        }
    }

    public static void invalidate() {
        synchronized (CACHE) { CACHE.clear(); }
    }

    public static void invalidate(String key) {
        if (key == null) return;
        synchronized (CACHE) { CACHE.remove(key); }
    }

    public static Uri resolve(String value) throws IOException {
        if (value == null) throw new IOException("Empty media URI");
        if (value.startsWith("content://") || value.startsWith("file://")) {
            return Uri.parse(value);
        }

        Entry entry;
        synchronized (CACHE) { entry = CACHE.get(value); }
        if (entry != null && SystemClock.elapsedRealtime() - entry.created < 10 * 60_000L) {
            return entry.uri;
        }

        try {
            StreamingService svc = ServiceList.YouTube;
            String targetUrl;
            if (value.startsWith("eco-search://")) {
                targetUrl = resolveBestYoutubeFromSearch(value);
            } else {
                StreamingService detected = serviceForUrl(value);
                if (detected == ServiceList.SoundCloud || detected == ServiceList.Bandcamp) {
                    svc = detected;
                    targetUrl = value;
                } else {
                    targetUrl = Urls.track(value);
                }
            }

            AudioStream best = null;
            int bestScore = Integer.MIN_VALUE;
            for (AudioStream a : StreamInfo.getInfo(svc, targetUrl).getAudioStreams()) {
                if (!a.isUrl() || a.getDeliveryMethod() != DeliveryMethod.PROGRESSIVE_HTTP) continue;
                int rate = a.getAverageBitrate();
                int score = rate > 0 && rate <= 160 ? 10000 + rate : (rate > 160 ? 5000 - rate : -10000);
                if (score > bestScore) { best = a; bestScore = score; }
            }
            if (best == null) throw new IOException("No compatible audio stream");
            Uri uri = Uri.parse(best.getContent());
            if (!"https".equals(uri.getScheme())) throw new IOException("Unsafe audio stream URL");
            synchronized (CACHE) { CACHE.put(value, new Entry(uri)); }
            return uri;
        } catch (Exception e) {
            throw new IOException("Audio stream resolution failed", e);
        }
    }

    private static String resolveBestYoutubeFromSearch(String searchUri) throws Exception {
        URI u = URI.create(searchUri);
        String artist = "", title = "";
        int expectedDur = 0;
        String q = u.getRawQuery() == null ? "" : u.getRawQuery();
        for (String pair : q.split("&")) {
            String[] kv = pair.split("=", 2);
            if (kv.length != 2) continue;
            if ("a".equals(kv[0])) artist = URLDecoder.decode(kv[1], StandardCharsets.UTF_8);
            else if ("t".equals(kv[0])) title = URLDecoder.decode(kv[1], StandardCharsets.UTF_8);
            else if ("d".equals(kv[0])) {
                try { expectedDur = Integer.parseInt(kv[1]); } catch (NumberFormatException ignored) { }
            }
        }
        String query = artist.isEmpty() ? title : (artist + " " + title);
        SearchInfo info = SearchInfo.getInfo(ServiceList.YouTube,
            ServiceList.YouTube.getSearchQHFactory().fromQuery(query));

        StreamInfoItem best = null;
        int bestScore = Integer.MIN_VALUE;
        int checked = 0;
        for (InfoItem item : info.getRelatedItems()) {
            if (!(item instanceof StreamInfoItem)) continue;
            StreamInfoItem si = (StreamInfoItem) item;
            if (si.getUrl() == null || si.getUrl().isEmpty()) continue;
            int sc = scoreYoutubeCandidate(artist, title, expectedDur, si.getName(), si.getUploaderName(), (int) si.getDuration());
            if (sc > bestScore) {
                bestScore = sc;
                best = si;
            }
            if (++checked >= 6) break;
        }
        if (best == null) throw new IOException("No YouTube search results");
        return Urls.track(best.getUrl());
    }

    static int scoreYoutubeCandidate(String artist, String title, int expectedDurSecs,
                                     String candTitle, String candChannel, int candDurSecs) {
        int score = 0;
        String nt = SetExpr.normalizeText(title);
        String na = SetExpr.normalizeText(artist);
        String ct = SetExpr.normalizeText(candTitle);
        String cc = SetExpr.normalizeText(candChannel);

        if (!nt.isEmpty() && ct.contains(nt)) score += 60;
        else {
            int hits = 0, total = 0;
            for (String w : nt.split("\\s+")) {
                if (w.length() < 2) continue;
                total++;
                if (ct.contains(w)) hits++;
            }
            if (total > 0) score += (hits * 45) / total;
            else score -= 30;
        }
        if (!na.isEmpty() && (ct.contains(na) || cc.contains(na))) score += 30;
        if (candChannel != null && candChannel.toLowerCase(Locale.ROOT).contains("topic")) score += 25;

        String rawLower = candTitle == null ? "" : candTitle.toLowerCase(Locale.ROOT);
        boolean wantLive = title != null && title.toLowerCase(Locale.ROOT).contains("live");
        if (!wantLive && (rawLower.contains("live") || rawLower.contains("concert") || rawLower.contains("full album"))) {
            score -= 55;
        }
        if (expectedDurSecs > 0 && candDurSecs > 0) {
            int diff = Math.abs(expectedDurSecs - candDurSecs);
            if (diff <= 5) score += 45;
            else if (diff <= 15) score += 25;
            else if (diff <= 45) score += 5;
            else score -= Math.min(80, diff / 4);
        }
        return score;
    }

    private static String fetchPublicHtml(String url) throws IOException {
        Request req = new Request.Builder()
            .url(url)
            .header("User-Agent", BROWSER_UA)
            .build();
        try (Response res = EcoApp.httpClient().newCall(req).execute()) {
            if (!res.isSuccessful() || res.body() == null) throw new IOException("HTTP " + res.code());
            return res.body().string();
        }
    }

    private static JSONObject optPointerObj(JSONObject root, String... keys) {
        JSONObject cur = root;
        for (String k : keys) {
            if (cur == null) return null;
            cur = cur.optJSONObject(k);
        }
        return cur;
    }

    private static JSONArray optPointerArr(JSONObject root, String... keys) {
        if (keys.length == 0) return null;
        JSONObject cur = root;
        for (int i = 0; i < keys.length - 1; i++) {
            if (cur == null) return null;
            cur = cur.optJSONObject(keys[i]);
        }
        return cur == null ? null : cur.optJSONArray(keys[keys.length - 1]);
    }

    private static String optPointerString(JSONObject root, String... keys) {
        if (keys.length == 0) return null;
        JSONObject cur = root;
        for (int i = 0; i < keys.length - 1; i++) {
            if (cur == null) return null;
            cur = cur.optJSONObject(keys[i]);
        }
        return cur == null ? null : cur.optString(keys[keys.length - 1], null);
    }

    private static String enc(String s) {
        return URLEncoder.encode(s == null ? "" : s, StandardCharsets.UTF_8);
    }
}
