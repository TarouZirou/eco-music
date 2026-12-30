package dev.sapi.ecomusic;

import java.net.URI;
import java.net.URLDecoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Multi-site music URL and local URI validator/classifier.
 * Supports YouTube / YouTube Music, Spotify, Apple Music, SoundCloud, Bandcamp,
 * generic HTTPS music links, and Android local content/file URIs.
 */
public final class Urls {
    private static final Set<String> HOSTS = Set.of(
        "music.youtube.com", "youtube.com", "www.youtube.com", "m.youtube.com"
    );
    private static final Set<String> YT_HOSTS = Set.of(
        "music.youtube.com", "youtube.com", "www.youtube.com", "m.youtube.com", "youtu.be"
    );
    public static final Set<String> AUDIO_EXTENSIONS = Set.of(
        "mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma",
        "webm", "mkv", "mka", "aiff", "aif", "alac", "ape", "wv", "mpc"
    );

    public enum InputKind {
        YOUTUBE_PLAYLIST,
        YOUTUBE_TRACK,
        SPOTIFY_TRACK,
        SPOTIFY_ALBUM,
        SPOTIFY_PLAYLIST,
        APPLE_MUSIC_TRACK,
        APPLE_MUSIC_COLLECTION,
        REMOTE_AUDIO,
        LOCAL_URI
    }

    public static final class ParsedInput {
        public final InputKind kind;
        public final String id;
        public final String canonical;
        public final String songId;
        public final boolean likelySingle;

        public ParsedInput(InputKind kind, String id, String canonical, String songId, boolean likelySingle) {
            this.kind = kind;
            this.id = id;
            this.canonical = canonical;
            this.songId = songId;
            this.likelySingle = likelySingle;
        }

        public boolean isSingleTrack() {
            switch (kind) {
                case YOUTUBE_TRACK:
                case SPOTIFY_TRACK:
                case APPLE_MUSIC_TRACK:
                    return true;
                case REMOTE_AUDIO:
                case LOCAL_URI:
                    return likelySingle;
                default:
                    return false;
            }
        }
    }

    private static String decode(String value) {
        return URLDecoder.decode(value, StandardCharsets.UTF_8);
    }

    private static String id(String value, String key) {
        URI u = URI.create(value.trim());
        String host = u.getHost() == null ? "" : u.getHost().toLowerCase(Locale.ROOT);
        if (!"https".equalsIgnoreCase(u.getScheme()) || !HOSTS.contains(host) || u.getUserInfo() != null
            || (u.getPort() != -1 && u.getPort() != 443)) {
            throw new IllegalArgumentException("YouTube MusicのHTTPS URLを入力してください");
        }
        String result = null;
        for (String pair : (u.getRawQuery() == null ? "" : u.getRawQuery()).split("&")) {
            String[] kv = pair.split("=", 2);
            if (kv.length == 2 && key.equals(decode(kv[0]))) {
                if (result != null) throw new IllegalArgumentException("IDが重複しています");
                result = decode(kv[1]);
            }
        }
        if (result == null || !result.matches("[A-Za-z0-9_-]{2,200}")) {
            throw new IllegalArgumentException("再生リストURLを確認してください");
        }
        return result;
    }

    public static String playlist(String value) {
        String id = id(value, "list");
        if (isDisallowedAutoList(id)) {
            throw new IllegalArgumentException("ラジオではなく固定の再生リストを選んでください");
        }
        return "https://www.youtube.com/playlist?list=" + id;
    }

    private static boolean isDisallowedAutoList(String id) {
        if (id == null) return true;
        if (id.startsWith("RDCLAK5uy_")) return false; // Public YouTube Music curated playlists
        return id.startsWith("RD") || id.startsWith("UL");
    }

    /** Extracts the first HTTPS or local URI token from pasted share text, or null if none found. */
    public static String extractFirstUrl(String raw) {
        if (raw == null) return null;
        for (String tok : raw.trim().split("\\s+")) {
            String cleaned = tok.replaceAll("^[<(\\[「『\"']+|[>)\\]」』\"'.,;!?]+$", "");
            if (cleaned.startsWith("https://") || cleaned.startsWith("content://") || cleaned.startsWith("file://")) {
                return cleaned;
            }
        }
        return null;
    }

    public static String videoId(String value) {
        String trimmed = value == null ? "" : value.trim();
        URI u = URI.create(trimmed);
        String host = u.getHost() == null ? "" : u.getHost().toLowerCase(Locale.ROOT);
        if ("youtu.be".equals(host) && "https".equals(u.getScheme())) {
            String path = u.getPath() == null ? "" : u.getPath();
            String seg = path.startsWith("/") ? path.substring(1) : path;
            int slash = seg.indexOf('/');
            if (slash >= 0) seg = seg.substring(0, slash);
            if (isTrackId(seg)) return seg;
        }
        String vid = id(trimmed, "v");
        if (vid.length() != 11) throw new IllegalArgumentException("不正な動画ID");
        return vid;
    }

    public static String track(String value) {
        return "https://www.youtube.com/watch?v=" + videoId(value);
    }

    public static boolean isTrackId(String id) {
        return id != null && id.matches("[A-Za-z0-9_-]{11}");
    }

    public static String thumbnail(String videoId) {
        if (!isTrackId(videoId)) throw new IllegalArgumentException("不正な動画ID");
        return "https://i.ytimg.com/vi/" + videoId + "/mqdefault.jpg";
    }

    static boolean isDisallowedHost(String host) {
        if (host == null) return true;
        String h = host.toLowerCase(Locale.ROOT);
        if (h.startsWith("[") && h.endsWith("]")) h = h.substring(1, h.length() - 1);
        if (h.isEmpty() || "localhost".equals(h) || h.endsWith(".local") || h.endsWith(".localhost")
            || "::1".equals(h) || "::".equals(h)) {
            return true;
        }
        String[] parts = h.split("\\.");
        if (parts.length == 4) {
            boolean allNum = true;
            int[] oct = new int[4];
            for (int i = 0; i < 4; i++) {
                try {
                    int v = Integer.parseInt(parts[i]);
                    if (v < 0 || v > 255) { allNum = false; break; }
                    oct[i] = v;
                } catch (NumberFormatException e) {
                    allNum = false;
                    break;
                }
            }
            if (allNum) {
                return oct[0] == 0 || oct[0] == 10 || oct[0] == 127
                    || (oct[0] == 169 && oct[1] == 254)
                    || (oct[0] == 172 && oct[1] >= 16 && oct[1] <= 31)
                    || (oct[0] == 192 && oct[1] == 168)
                    || (oct[0] == 100 && (oct[1] & 0xC0) == 64)
                    || oct[0] >= 224;
            }
        }
        return !h.contains(".");
    }

    public static boolean isSafeHttpsUrl(String raw) {
        if (raw == null || raw.trim().isEmpty()) return false;
        try {
            URI u = URI.create(raw.trim());
            return "https".equalsIgnoreCase(u.getScheme())
                && u.getUserInfo() == null
                && !isDisallowedHost(u.getHost());
        } catch (Exception e) {
            return false;
        }
    }

    public static boolean isAudioFileName(String name) {
        if (name == null) return false;
        int dot = name.lastIndexOf('.');
        if (dot < 0 || dot + 1 >= name.length()) return false;
        return AUDIO_EXTENSIONS.contains(name.substring(dot + 1).toLowerCase(Locale.ROOT));
    }

    public static ParsedInput classifyInput(String raw) {
        if (raw == null) throw new IllegalArgumentException("Empty URL");
        String trimmed = raw.trim();
        if (trimmed.isEmpty()) throw new IllegalArgumentException("Empty URL");

        // Local Android content:// or file:// URI
        if (trimmed.startsWith("content://") || trimmed.startsWith("file://")) {
            boolean isTree = trimmed.contains("/tree/") && !trimmed.contains("/document/");
            return new ParsedInput(InputKind.LOCAL_URI, trimmed, trimmed, null, !isTree);
        }

        URI u;
        try {
            u = URI.create(trimmed);
        } catch (Exception e) {
            throw new IllegalArgumentException("Invalid URL");
        }
        if (!"https".equalsIgnoreCase(u.getScheme())
            || u.getUserInfo() != null
            || (u.getPort() != -1 && u.getPort() != 443)
            || u.getHost() == null) {
            throw new IllegalArgumentException("Only HTTPS URLs or local URIs are supported");
        }
        String host = u.getHost().toLowerCase(Locale.ROOT);
        if (isDisallowedHost(host)) {
            throw new IllegalArgumentException("Untrusted host");
        }

        List<String> segs = pathSegments(u.getRawPath());

        // 1. YouTube / YouTube Music
        if (YT_HOSTS.contains(host)) {
            List<String> listIds = new ArrayList<>();
            String vidId = null;
            String q = u.getRawQuery() == null ? "" : u.getRawQuery();
            for (String pair : q.split("&")) {
                if (pair.isEmpty()) continue;
                String[] kv = pair.split("=", 2);
                String k = decode(kv[0]);
                String v = kv.length == 2 ? decode(kv[1]) : "";
                if ("list".equals(k) && !v.isEmpty()) {
                    listIds.add(v);
                } else if ("v".equals(k) && isTrackId(v)) {
                    vidId = v;
                }
            }
            if (vidId == null) {
                if ("youtu.be".equals(host) && !segs.isEmpty() && isTrackId(segs.get(0))) {
                    vidId = segs.get(0);
                } else if (segs.size() >= 2
                    && ("shorts".equals(segs.get(0)) || "live".equals(segs.get(0)) || "embed".equals(segs.get(0)))
                    && isTrackId(segs.get(1))) {
                    vidId = segs.get(1);
                }
            }
            boolean pathIsPlaylist = u.getRawPath() != null && u.getRawPath().startsWith("/playlist");
            if (listIds.size() == 1) {
                String lid = listIds.get(0);
                if (lid.matches("[A-Za-z0-9_-]{2,200}") && !isDisallowedAutoList(lid)) {
                    return new ParsedInput(
                        InputKind.YOUTUBE_PLAYLIST, lid,
                        "https://www.youtube.com/playlist?list=" + lid, null, false
                    );
                } else if (pathIsPlaylist) {
                    throw new IllegalArgumentException("Auto-generated radio playlists are not supported");
                }
            }
            if (vidId != null) {
                return new ParsedInput(
                    InputKind.YOUTUBE_TRACK, vidId,
                    "https://www.youtube.com/watch?v=" + vidId, null, true
                );
            }
            throw new IllegalArgumentException("Invalid YouTube URL");
        }

        // 2. Spotify
        if ("open.spotify.com".equals(host) || "play.spotify.com".equals(host)) {
            int i = 0;
            if (i < segs.size() && segs.get(i).startsWith("intl-")) i++;
            if (i < segs.size() && "embed".equals(segs.get(i))) i++;
            if (i + 1 < segs.size()) {
                String kindStr = segs.get(i);
                String sid = segs.get(i + 1);
                if (sid.matches("[A-Za-z0-9]{10,40}")) {
                    if ("track".equals(kindStr)) {
                        return new ParsedInput(InputKind.SPOTIFY_TRACK, sid, "https://open.spotify.com/track/" + sid, null, true);
                    } else if ("album".equals(kindStr)) {
                        return new ParsedInput(InputKind.SPOTIFY_ALBUM, sid, "https://open.spotify.com/album/" + sid, null, false);
                    } else if ("playlist".equals(kindStr)) {
                        return new ParsedInput(InputKind.SPOTIFY_PLAYLIST, sid, "https://open.spotify.com/playlist/" + sid, null, false);
                    }
                }
            }
            throw new IllegalArgumentException("Invalid Spotify URL");
        }

        // 3. Apple Music
        if ("music.apple.com".equals(host) || "geo.music.apple.com".equals(host)) {
            String songId = null;
            String q = u.getRawQuery() == null ? "" : u.getRawQuery();
            for (String pair : q.split("&")) {
                String[] kv = pair.split("=", 2);
                if (kv.length == 2 && "i".equals(kv[0]) && kv[1].matches("[0-9]+")) {
                    songId = kv[1];
                }
            }
            boolean isSong = segs.contains("song");
            boolean isCollection = segs.contains("album") || segs.contains("playlist");
            if (isSong || isCollection) {
                boolean single = isSong || songId != null;
                return new ParsedInput(
                    single ? InputKind.APPLE_MUSIC_TRACK : InputKind.APPLE_MUSIC_COLLECTION,
                    trimmed, trimmed, songId, single
                );
            }
            throw new IllegalArgumentException("Invalid Apple Music URL");
        }

        // 4. SoundCloud / Bandcamp / other HTTPS music sites
        String lowerPath = u.getRawPath() == null ? "" : u.getRawPath().toLowerCase(Locale.ROOT);
        boolean likelySingle;
        if ("soundcloud.com".equals(host) || host.endsWith(".soundcloud.com")) {
            likelySingle = !lowerPath.contains("/sets/") && !lowerPath.endsWith("/tracks") && !lowerPath.endsWith("/likes");
        } else if ("bandcamp.com".equals(host) || host.endsWith(".bandcamp.com")) {
            likelySingle = lowerPath.contains("/track/");
        } else {
            likelySingle = !lowerPath.contains("playlist") && !lowerPath.contains("/album") && !lowerPath.contains("/sets/");
        }
        return new ParsedInput(InputKind.REMOTE_AUDIO, trimmed, trimmed, null, likelySingle);
    }

    private static List<String> pathSegments(String rawPath) {
        List<String> out = new ArrayList<>();
        if (rawPath == null) return out;
        for (String seg : rawPath.split("/")) {
            if (!seg.isEmpty()) out.add(seg);
        }
        return out;
    }
}
