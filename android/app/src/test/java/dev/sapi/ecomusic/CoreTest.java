package dev.sapi.ecomusic;

import org.junit.Test;
import static org.junit.Assert.*;
import java.util.*;
import java.util.regex.Pattern;

public class CoreTest {
    @Test public void canonicalPlaylist() {
        assertEquals("https://www.youtube.com/playlist?list=PLabc_12",
            Urls.playlist("https://music.youtube.com/watch?v=abcdefghijk&list=PLabc_12"));
    }

    @Test public void rejectForeignOrigins() {
        for (String s : List.of("http://youtube.com/?list=PL123", "https://youtube.com.evil.test/?list=PL123",
            "file:///tmp/a", "https://x@youtube.com/?list=PL123", "https://youtube.com/?list=PL1&list=PL2",
            "https://youtube.com/?list=RD123")) {
            assertThrows(IllegalArgumentException.class, () -> Urls.playlist(s));
        }
    }

    @Test public void validatesTrack() {
        assertEquals("https://www.youtube.com/watch?v=abcdefghijk",
            Urls.track("https://music.youtube.com/watch?v=abcdefghijk"));
        assertEquals("abcdefghijk", Urls.videoId("https://music.youtube.com/watch?v=abcdefghijk"));
        assertEquals("abcdefghijk", Urls.videoId("https://youtu.be/abcdefghijk"));
        assertEquals("https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg", Urls.thumbnail("abcdefghijk"));
        assertThrows(IllegalArgumentException.class, () -> Urls.track("https://youtube.com/watch?v=invalid"));
        assertThrows(IllegalArgumentException.class, () -> Urls.thumbnail("../bad"));
    }

    @Test public void classifiesMultiSiteInputs() {
        assertEquals(Urls.InputKind.YOUTUBE_TRACK, Urls.classifyInput("https://youtu.be/6Ks9W4VGmbw").kind);
        assertEquals(Urls.InputKind.SPOTIFY_PLAYLIST,
            Urls.classifyInput("https://open.spotify.com/playlist/6U7YflqS9WyaJse5H7dyee?si=abc").kind);
        assertEquals(Urls.InputKind.SPOTIFY_TRACK,
            Urls.classifyInput("https://open.spotify.com/intl-ja/track/4cOdK2wGLETKBW3PvgPWqT").kind);
        assertEquals(Urls.InputKind.APPLE_MUSIC_TRACK,
            Urls.classifyInput("https://music.apple.com/us/album/dark-side/1065973699?i=1065973702").kind);
        assertEquals(Urls.InputKind.APPLE_MUSIC_COLLECTION,
            Urls.classifyInput("https://music.apple.com/us/album/dark-side/1065973699").kind);
        assertTrue(Urls.classifyInput("https://soundcloud.com/artist/my-song").isSingleTrack());
        assertFalse(Urls.classifyInput("https://soundcloud.com/artist/sets/my-playlist").isSingleTrack());
        assertTrue(Urls.classifyInput("https://artist.bandcamp.com/track/song").isSingleTrack());
        assertFalse(Urls.classifyInput("https://artist.bandcamp.com/album/alb").isSingleTrack());
        assertEquals(Urls.InputKind.LOCAL_URI, Urls.classifyInput("content://com.android.providers/document/123").kind);
    }

    @Test public void parsesAndEvaluatesSetExpressions() {
        SetExpr u = SetExpr.parse("(https://www.youtube.com/playlist?list=PLaaa) | (https://www.youtube.com/playlist?list=PLbbb)");
        assertEquals(SetExpr.Op.UNION, u.op);
        assertTrue(u.isCompound());

        SetExpr inter = SetExpr.parse("(https://www.youtube.com/watch?v=abcdefghijk&list=PLaaa)&(https://www.youtube.com/watch?v=12345678901&list=PLbbb)");
        assertEquals(SetExpr.Op.INTERSECT, inter.op);

        // Single URL containing '&' in query string is NOT split
        SetExpr single = SetExpr.parse("https://www.youtube.com/watch?v=abcdefghijk&list=PLaaa");
        assertFalse(single.isCompound());
        assertEquals("https://www.youtube.com/playlist?list=PLaaa", single.canonical());

        // Precedence: A | B & C == A | (B & C)
        SetExpr prec = SetExpr.parse("https://youtu.be/aaaaaaaaaaa | https://youtu.be/bbbbbbbbbbb & https://youtu.be/ccccccccccc");
        assertEquals(SetExpr.Op.UNION, prec.op);
        assertEquals(SetExpr.Op.INTERSECT, prec.right.op);

        // Cross-platform track set matching
        Extractor.Track ytA = new Extractor.Track("Steve Reich - Four Organs (Official Audio)", "https://www.youtube.com/watch?v=aaaaaaaaaaa");
        Extractor.Track ytB = new Extractor.Track("Camel - Nimrodel", "https://www.youtube.com/watch?v=bbbbbbbbbbb");
        Extractor.Track spA = Extractor.Track.fromSearch("Steve Reich", "Four Organs", "Steve Reich - Four Organs", 940, null);
        Extractor.Track ytC = new Extractor.Track("Pink Floyd - Echoes", "https://www.youtube.com/watch?v=ccccccccccc");

        assertEquals(3, SetExpr.evalUnion(List.of(ytA, ytB), List.of(spA, ytC)).size());
        assertEquals(1, SetExpr.evalIntersect(List.of(ytA, ytB), List.of(spA, ytC)).size());
        assertEquals(1, SetExpr.evalDiff(List.of(ytA, ytB), List.of(spA)).size());
        assertEquals(2, SetExpr.evalXor(List.of(ytA, ytB), List.of(spA, ytC)).size());
    }

    @Test public void smartYoutubeScorerPrefersExactTrackOverLiveConcert() {
        int studio = Extractor.scoreYoutubeCandidate("Steve Reich", "Four Organs", 940,
            "Four Organs", "Steve Reich - Topic", 942);
        int wrongLive = Extractor.scoreYoutubeCandidate("Steve Reich", "Four Organs", 940,
            "Steve Reich - Music for 18 Musicians (Live Concert)", "Random Channel", 3400);
        assertTrue(studio > wrongLive);
    }

    @Test public void filtersUnavailableTitles() {
        assertTrue(Extractor.isUnavailableTitle("[Deleted video]"));
        assertTrue(Extractor.isUnavailableTitle("[Private video]"));
        assertTrue(Extractor.isUnavailableTitle("削除された動画"));
        assertFalse(Extractor.isUnavailableTitle("Four Organs"));
    }

    @Test public void pcreRegexSupportsLookaround() {
        Pattern p = Pattern.compile("^(?!.*Live).*Organs", Pattern.CASE_INSENSITIVE);
        assertTrue(p.matcher("Steve Reich - Four Organs").find());
        assertFalse(p.matcher("Steve Reich - Four Organs (Live)").find());
    }

    @Test public void i18nCoversAllNineLanguages() {
        assertEquals(9, I18n.Lang.values().length);
        assertEquals(I18n.Lang.JA, I18n.Lang.fromTag("ja-JP"));
        assertEquals(I18n.Lang.ZH_HANT, I18n.Lang.fromTag("zh-TW"));
        assertEquals(I18n.Lang.ZH_HANS, I18n.Lang.fromTag("zh-CN"));
        for (I18n.Lang l : I18n.Lang.values()) {
            I18n.Strings s = I18n.of(l);
            assertFalse(s.btnLoad.isEmpty());
            assertFalse(s.statusPlaying.isEmpty());
            assertFalse(s.searchHint.isEmpty());
        }
    }

    @Test public void shuffleVisitsEveryEntryOnce() {
        List<Integer> source = new ArrayList<>();
        for (int i = 0; i < 2000; i++) source.add(i);
        for (int seed = 0; seed < 20; seed++) {
            List<Integer> out = QueueOrder.shuffled(source, -1, new Random(seed));
            assertNotEquals(source, out);
            Collections.sort(out);
            assertEquals(source, out);
        }
    }

    @Test public void selectedFirstPreservesDuplicateOccurrences() {
        List<String> input = List.of("A", "B", "A", "C");
        List<String> result = QueueOrder.shuffled(input, 2, new Random(5));
        assertEquals("A", result.get(0));
        assertEquals(2, Collections.frequency(result, "A"));
        assertEquals(4, result.size());
        assertEquals(List.of("A", "B", "A", "C"), input);
    }

    @androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
    @Test public void chunkedHttpRangeHelpersParseAndClampCorrectly() {
        assertEquals(3842190L, ChunkedHttpDataSource.parseClen(
            "https://rr1---sn.googlevideo.com/videoplayback?expire=1799999999&clen=3842190&itag=251"));
        assertEquals(-1L, ChunkedHttpDataSource.parseClen("https://example.com/audio.opus"));

        assertEquals(3842190L, ChunkedHttpDataSource.parseTotalFromContentRange("bytes 0-524287/3842190"));
        assertEquals(3842190L, ChunkedHttpDataSource.parseTotalFromContentRange("bytes */3842190"));
        assertEquals(-1L, ChunkedHttpDataSource.parseTotalFromContentRange("bytes 0-524287/*"));
        assertEquals(524288L, ChunkedHttpDataSource.parseSpanFromContentRange("bytes 0-524287/3842190"));

        long chunk = ChunkedHttpDataSource.DEFAULT_CHUNK_BYTES;
        assertEquals(chunk - 1L, ChunkedHttpDataSource.computeChunkEnd(0L, chunk, -1L, 3842190L));
        assertEquals(3842189L, ChunkedHttpDataSource.computeChunkEnd(3800000L, chunk, -1L, 3842190L));
        assertEquals(16383L, ChunkedHttpDataSource.computeChunkEnd(0L, chunk, 16384L, 3842190L));
    }

    @Test public void trackChunkCacheServesSlicesAndBoundsMemory() {
        TrackChunkCache cache = new TrackChunkCache(128 * 1024L);
        byte[] a = new byte[64 * 1024];
        byte[] b = new byte[64 * 1024];
        byte[] c = new byte[64 * 1024];
        a[100] = 42;
        b[0] = 77;
        c[10] = 99;

        cache.put("track1", 0L, a);
        cache.put("track1", 64 * 1024L, b);
        cache.putTotalLength("track1", 500_000L);
        assertEquals(128 * 1024L, cache.sizeBytes());
        assertEquals(500_000L, cache.getTotalLength("track1"));

        TrackChunkCache.Slice hitA = cache.find("track1", 100L);
        assertNotNull(hitA);
        assertEquals(42, hitA.data[hitA.offset]);
        assertEquals(64 * 1024 - 100, hitA.length);

        // Inserting third chunk evicts LRU (b, since a was just touched!)
        cache.put("track1", 128 * 1024L, c);
        assertEquals(128 * 1024L, cache.sizeBytes());
        assertNotNull(cache.find("track1", 0L));
        assertNull(cache.find("track1", 64 * 1024L));
        assertNotNull(cache.find("track1", 128 * 1024L + 10));

        // Switching track immediately drops previous track chunks
        cache.put("track2", 0L, b);
        assertEquals(64 * 1024L, cache.sizeBytes());
        assertNull(cache.find("track1", 0L));
        assertEquals(-1L, cache.getTotalLength("track1"));
        assertNotNull(cache.find("track2", 0L));
    }

    @Test public void trackFilterHandlesRegexCaseAndErrors() {
        List<Extractor.Track> list = List.of(
            new Extractor.Track("Steve Reich - Four Organs", "https://www.youtube.com/watch?v=aaaaaaaaaaa"),
            new Extractor.Track("Steve Reich - Four Organs (Live)", "https://www.youtube.com/watch?v=bbbbbbbbbbb"),
            new Extractor.Track("Camel - Nimrodel", "https://www.youtube.com/watch?v=ccccccccccc")
        );
        TrackFilter.Result all = TrackFilter.apply(list, "", false);
        assertFalse(all.hasError());
        assertEquals(3, all.titles.size());

        TrackFilter.Result studio = TrackFilter.apply(list, "^(?!.*live).*organs", false);
        assertFalse(studio.hasError());
        assertEquals(List.of(0), studio.indices);

        TrackFilter.Result caseSensitive = TrackFilter.apply(list, "organs", true);
        assertEquals(0, caseSensitive.indices.size());

        TrackFilter.Result bad = TrackFilter.apply(list, "[unclosed", false);
        assertTrue(bad.hasError());
    }

    @Test public void extractsUrlsFromShareTextAndAllowsCuratedYtMusicLists() {
        assertEquals("https://youtu.be/dQw4w9WgXcQ?si=abc",
            Urls.extractFirstUrl("Rick Astley - Never Gonna Give You Up https://youtu.be/dQw4w9WgXcQ?si=abc"));
        assertEquals("https://www.youtube.com/playlist?list=RDCLAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY",
            Urls.playlist("https://music.youtube.com/playlist?list=RDCLAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY"));
        assertEquals("https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            Urls.track("HTTPS://WWW.YOUTUBE.COM/watch?v=dQw4w9WgXcQ"));
    }

    @Test public void appleMusicParserHandlesMusicCompositionSingleSongs() {
        String html = "<script type=\"application/ld+json\">"
            + "{\"@type\":\"MusicComposition\",\"name\":\"Speak to Me\",\"timeRequired\":\"PT1M4S\","
            + "\"image\":\"https://is1-ssl.mzstatic.com/img.jpg\","
            + "\"audio\":{\"@type\":\"MusicRecording\",\"name\":\"Speak to Me\",\"duration\":\"PT1M4S\","
            + "\"byArtist\":[{\"@type\":\"MusicGroup\",\"name\":\"Pink Floyd\"}]}}"
            + "</script>";
        ExternalSources.ParsedCollection parsed = ExternalSources.parseAppleMusicHtml(html, "1065973702");
        assertEquals("Speak to Me", parsed.title);
        assertEquals(1, parsed.tracks.size());
        assertEquals("Pink Floyd - Speak to Me", parsed.tracks.get(0).title);
        assertEquals(64, parsed.tracks.get(0).expectedDurationSecs);

        String albumHtml = "<script type=\"application/ld+json\">"
            + "{\"@type\":\"MusicAlbum\",\"name\":\"Dark Side\",\"byArtist\":[{\"name\":\"Pink Floyd\"}],"
            + "\"tracks\":[{\"@type\":\"MusicRecording\",\"name\":\"Time\",\"duration\":\"PT6M53S\"}]}"
            + "</script>";
        ExternalSources.ParsedCollection album = ExternalSources.parseAppleMusicHtml(albumHtml, null);
        assertEquals("Dark Side", album.title);
        assertEquals(1, album.tracks.size());
        assertEquals("Pink Floyd - Time", album.tracks.get(0).title);
        assertEquals(413, album.tracks.get(0).expectedDurationSecs);
    }
}
