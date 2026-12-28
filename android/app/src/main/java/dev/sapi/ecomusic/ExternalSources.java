package dev.sapi.ecomusic;

import java.io.IOException;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import okhttp3.Request;
import okhttp3.Response;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Public metadata loaders for external streaming catalogs (Spotify Embed + Pathfinder pagination,
 * Apple Music JSON-LD) extracted from {@link Extractor}.
 */
final class ExternalSources {
    private static final String SPOTIFY_PATHFINDER_URL = "https://api-partner.spotify.com/pathfinder/v2/query";
    private static final String SPOTIFY_FETCH_PLAYLIST_HASH =
        "73a3b3470804983e4d55d83cd6cc99715019228fd999d51429cc69473a18789d";
    private static final String BROWSER_UA =
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    private ExternalSources() {}

    static final class SpotifyPage {
        final String title;
        final List<Extractor.Track> tracks;
        final int rawLen;
        final int totalCount;

        SpotifyPage(String title, List<Extractor.Track> tracks, int rawLen, int totalCount) {
            this.title = title;
            this.tracks = tracks;
            this.rawLen = rawLen;
            this.totalCount = totalCount;
        }
    }

    // ---- Spotify (Public Embed + Unlimited Pathfinder Playlist Pagination) ----

    static Extractor.LoadedSource loadSpotify(Urls.ParsedInput input) throws Exception {
        String k = input.kind == Urls.InputKind.SPOTIFY_TRACK ? "track"
            : (input.kind == Urls.InputKind.SPOTIFY_ALBUM ? "album" : "playlist");
        String html = fetchPublicHtml("https://open.spotify.com/embed/" + k + "/" + input.id);
        JSONObject root = extractSpotifyNextData(html);

        if (input.kind == Urls.InputKind.SPOTIFY_PLAYLIST) {
            String token = optPointerString(root, "props", "pageProps", "state", "settings", "session", "accessToken");
            if (token != null && !token.isEmpty()) {
                try {
                    SpotifyPage sp = fetchSpotifyPlaylistPage(input.id, token, 0, Extractor.PAGE_SIZE);
                    if (!sp.tracks.isEmpty()) {
                        boolean hasMore = sp.rawLen > 0 && (sp.totalCount < 0 || sp.rawLen < sp.totalCount);
                        Extractor.PageCursor next = hasMore
                            ? Extractor.PageCursor.forSpotify(input.id, token, sp.rawLen, sp.totalCount) : null;
                        String title = sp.title != null && !sp.title.isEmpty() ? sp.title : "Spotify Playlist";
                        return new Extractor.LoadedSource(title, input.canonical, sp.tracks, false, next, sp.totalCount);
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

        List<Extractor.Track> tracks = new ArrayList<>();
        JSONArray trackList = entity.optJSONArray("trackList");
        if (trackList != null && trackList.length() > 0) {
            for (int i = 0; i < trackList.length(); i++) {
                JSONObject item = trackList.optJSONObject(i);
                if (item == null) continue;
                String tName = item.optString("title", "").trim();
                if (tName.isEmpty() || Extractor.isUnavailableTitle(tName)) continue;
                String artist = item.optString("subtitle", "").trim();
                int dur = (int) ((item.optLong("duration", 0) + 500) / 1000);
                String display = artist.isEmpty() ? tName : (artist + " - " + tName);
                tracks.add(Extractor.Track.fromSearch(artist, tName, display, dur, cover));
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
            tracks.add(Extractor.Track.fromSearch(artist, title, display, dur, cover));
        }
        if (tracks.isEmpty()) throw new IOException("No Spotify tracks found");
        return Extractor.buildBufferedSource(title, input.canonical, tracks, input.isSingleTrack());
    }

    static Extractor.LoadedPage loadNextSpotifyPage(Extractor.PageCursor cursor) throws Exception {
        String token = cursor.spotifyToken;
        SpotifyPage sp;
        try {
            sp = fetchSpotifyPlaylistPage(cursor.spotifyId, token, cursor.spotifyNextOffset, Extractor.PAGE_SIZE);
        } catch (Exception firstErr) {
            if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
            String html = fetchPublicHtml("https://open.spotify.com/embed/playlist/" + cursor.spotifyId);
            JSONObject nextData = extractSpotifyNextData(html);
            String refreshed = optPointerString(nextData, "props", "pageProps", "state", "settings", "session", "accessToken");
            if (refreshed == null || refreshed.isEmpty()) throw firstErr;
            token = refreshed;
            sp = fetchSpotifyPlaylistPage(cursor.spotifyId, token, cursor.spotifyNextOffset, Extractor.PAGE_SIZE);
        }
        int total = sp.totalCount >= 0 ? sp.totalCount : cursor.totalHint;
        int advanced = cursor.spotifyNextOffset + sp.rawLen;
        boolean hasMore = sp.rawLen > 0 && (total < 0 || advanced < total);
        Extractor.PageCursor next = hasMore
            ? Extractor.PageCursor.forSpotify(cursor.spotifyId, token, advanced, total) : null;
        return new Extractor.LoadedPage(sp.tracks, next, total);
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
            List<Extractor.Track> tracks = new ArrayList<>();
            int rawLen = items == null ? 0 : items.length();
            if (items != null) {
                for (int i = 0; i < items.length(); i++) {
                    JSONObject item = items.optJSONObject(i);
                    JSONObject data = optPointerObj(item, "itemV2", "data");
                    if (data == null) continue;
                    String tName = data.optString("name", "").trim();
                    if (tName.isEmpty() || Extractor.isUnavailableTitle(tName)) continue;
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
                    tracks.add(Extractor.Track.fromSearch(artist, tName, display, dur, cover));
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

    static Extractor.LoadedSource loadAppleMusic(Urls.ParsedInput input) throws Exception {
        String html = fetchPublicHtml(input.canonical);
        Pattern p = Pattern.compile("<script[^>]*type=[\"']application/ld\\+json[\"'][^>]*>(.*?)</script>",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
        Matcher m = p.matcher(html);
        String title = "Apple Music";
        List<Extractor.Track> tracks = new ArrayList<>();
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
                        if (tn.isEmpty() || Extractor.isUnavailableTitle(tn)) continue;
                        String ar = extractLdArtist(t);
                        if (ar.isEmpty()) ar = defaultArtist;
                        String disp = ar.isEmpty() ? tn : (ar + " - " + tn);
                        tracks.add(Extractor.Track.fromSearch(ar, tn, disp, parseIsoDuration(t.optString("duration", "")), cover));
                    }
                } else if ("MusicRecording".equals(type) && !name.isEmpty()) {
                    String disp = defaultArtist.isEmpty() ? name : (defaultArtist + " - " + name);
                    tracks.add(Extractor.Track.fromSearch(defaultArtist, name, disp, parseIsoDuration(obj.optString("duration", "")), cover));
                }
            } catch (Exception ignored) { }
        }
        if (tracks.isEmpty()) throw new IOException("No Apple Music tracks found");
        return Extractor.buildBufferedSource(title, input.canonical, tracks, input.isSingleTrack());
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

    // ---- Shared HTTP / JSON helpers ----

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

    static String enc(String s) {
        return URLEncoder.encode(s == null ? "" : s, StandardCharsets.UTF_8);
    }
}
