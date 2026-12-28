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
import org.schabi.newpipe.extractor.InfoItem;
import org.schabi.newpipe.extractor.Page;
import org.schabi.newpipe.extractor.ServiceList;
import org.schabi.newpipe.extractor.StreamingService;
import org.schabi.newpipe.extractor.playlist.PlaylistInfo;
import org.schabi.newpipe.extractor.search.SearchInfo;
import org.schabi.newpipe.extractor.stream.AudioStream;
import org.schabi.newpipe.extractor.stream.AudioTrackType;
import org.schabi.newpipe.extractor.stream.DeliveryMethod;
import org.schabi.newpipe.extractor.stream.StreamInfo;
import org.schabi.newpipe.extractor.stream.StreamInfoItem;

public final class Extractor {
    public static final int PAGE_SIZE = 100;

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
            String uri = "eco-search://track?a=" + ExternalSources.enc(a)
                + "&t=" + ExternalSources.enc(t) + "&d=" + Math.max(0, durSecs);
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
            case SPOTIFY_PLAYLIST:
                return ExternalSources.loadNextSpotifyPage(cursor);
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
                    Uri audioUri = pickBestAudioUri(info);
                    if (audioUri != null) {
                        synchronized (CACHE) { CACHE.put(input.canonical, new Entry(audioUri)); }
                    }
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
                return ExternalSources.loadSpotify(input);
            case APPLE_MUSIC_TRACK:
            case APPLE_MUSIC_COLLECTION:
                return ExternalSources.loadAppleMusic(input);
            case REMOTE_AUDIO:
                return loadRemote(input);
            case LOCAL_URI:
                return loadLocalUri(ctx, input.canonical);
            default:
                throw new IOException("Unsupported input");
        }
    }

    static LoadedSource buildBufferedSource(String title, String canonical, List<Track> all, boolean isSingle) {
        int total = all.size();
        if (total <= PAGE_SIZE) {
            return new LoadedSource(title, canonical, all, isSingle, null, total);
        }
        List<Track> first = new ArrayList<>(all.subList(0, PAGE_SIZE));
        List<Track> rem = new ArrayList<>(all.subList(PAGE_SIZE, total));
        return new LoadedSource(title, canonical, first, isSingle, PageCursor.forBuffered(rem, total), total);
    }

    // ---- SoundCloud / Bandcamp / Remote HTTPS ----

    private static LoadedSource loadRemote(Urls.ParsedInput input) throws Exception {
        StreamingService svc = serviceForUrl(input.canonical);
        if (svc == ServiceList.SoundCloud) {
            try {
                return loadViaNewPipe(svc, input);
            } catch (Exception npErr) {
                return ExternalSources.loadSoundCloud(input);
            }
        }
        if (svc != null) {
            return loadViaNewPipe(svc, input);
        }
        throw new IOException("Unsupported remote site on Android");
    }

    private static LoadedSource loadViaNewPipe(StreamingService svc, Urls.ParsedInput input) throws Exception {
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
                    String plName = info.getName();
                    if (plName == null || plName.trim().isEmpty()) {
                        plName = svc == ServiceList.Bandcamp ? "Bandcamp Album" : "Playlist";
                    }
                    return buildBufferedSource(plName, input.canonical, all, false);
                }
            } catch (Exception ignored) { }
        }
        StreamInfo s = StreamInfo.getInfo(svc, input.canonical);
        String title = s.getName() != null && !s.getName().isEmpty() ? s.getName() : input.canonical;
        String thumb = s.getThumbnails().isEmpty() ? null : s.getThumbnails().get(0).getUrl();
        Track t = new Track(title, input.canonical, "", "", (int) Math.max(0, s.getDuration()), thumb);
        return new LoadedSource(title, input.canonical, Collections.singletonList(t), true, null, 1);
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

            Uri uri = null;
            try {
                uri = pickBestAudioUri(StreamInfo.getInfo(svc, targetUrl));
            } catch (Exception npErr) {
                if (svc == ServiceList.SoundCloud) {
                    uri = resolveSoundCloudFallback(targetUrl);
                } else {
                    throw npErr;
                }
            }
            if (uri == null && svc == ServiceList.SoundCloud) {
                uri = resolveSoundCloudFallback(targetUrl);
            }
            if (uri == null) throw new IOException("No compatible audio stream");
            if (!"https".equals(uri.getScheme())) throw new IOException("Unsafe audio stream URL");
            synchronized (CACHE) { CACHE.put(value, new Entry(uri)); }
            return uri;
        } catch (Exception e) {
            throw new IOException("Audio stream resolution failed", e);
        }
    }

    private static Uri resolveSoundCloudFallback(String trackUrl) throws Exception {
        try {
            return Uri.parse(ExternalSources.resolveSoundCloudStreamUrl(trackUrl));
        } catch (Exception progressiveMissing) {
            // SoundCloud HLS-only tracks fall back to matching progressive audio on YouTube
            Track meta = ExternalSources.resolveSoundCloudMeta(trackUrl);
            String searchUri = Track.fromSearch(meta.artist, meta.searchTitle, meta.title, meta.expectedDurationSecs, null).url;
            String ytUrl = resolveBestYoutubeFromSearch(searchUri);
            Uri ytAudio = pickBestAudioUri(StreamInfo.getInfo(ServiceList.YouTube, ytUrl));
            if (ytAudio != null) return ytAudio;
            throw progressiveMissing;
        }
    }

    private static Uri pickBestAudioUri(StreamInfo info) {
        AudioStream best = null;
        int bestScore = Integer.MIN_VALUE;
        for (AudioStream a : info.getAudioStreams()) {
            if (!a.isUrl() || a.getDeliveryMethod() != DeliveryMethod.PROGRESSIVE_HTTP) continue;
            int rate = a.getAverageBitrate();
            int score = rate > 0 && rate <= 160 ? 10000 + rate : (rate > 160 ? 5000 - rate : -10000);
            AudioTrackType trackType = a.getAudioTrackType();
            if (trackType == AudioTrackType.DUBBED || trackType == AudioTrackType.DESCRIPTIVE) {
                score -= 2000;
            }
            if (score > bestScore) { best = a; bestScore = score; }
        }
        if (best == null || best.getContent() == null) return null;
        Uri uri = Uri.parse(best.getContent());
        return "https".equals(uri.getScheme()) ? uri : null;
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
}
