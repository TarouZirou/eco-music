package dev.sapi.ecomusic;

import java.util.ArrayList;
import java.util.List;
import java.util.regex.Pattern;

/**
 * Pure Java PCRE-compatible regex track filter (Unicode case & character classes).
 */
public final class TrackFilter {
    public static final class Result {
        public final List<Integer> indices;
        public final List<String> titles;
        public final String error;

        Result(List<Integer> indices, List<String> titles, String error) {
            this.indices = indices;
            this.titles = titles;
            this.error = error;
        }

        public boolean hasError() {
            return error != null;
        }
    }

    private TrackFilter() {}

    public static Result apply(List<Extractor.Track> tracks, String rawQuery, boolean caseSensitive) {
        String q = rawQuery == null ? "" : rawQuery.trim();
        List<Integer> indices = new ArrayList<>();
        List<String> titles = new ArrayList<>();
        if (q.isEmpty()) {
            for (int i = 0; i < tracks.size(); i++) {
                titles.add(tracks.get(i).title);
            }
            return new Result(indices, titles, null);
        }
        try {
            int flags = Pattern.UNICODE_CASE | Pattern.UNICODE_CHARACTER_CLASS;
            if (!caseSensitive) flags |= Pattern.CASE_INSENSITIVE;
            Pattern p = Pattern.compile(q, flags);
            for (int i = 0; i < tracks.size(); i++) {
                String title = tracks.get(i).title;
                if (p.matcher(title).find()) {
                    indices.add(i);
                    titles.add(title);
                }
            }
            return new Result(indices, titles, null);
        } catch (Exception e) {
            return new Result(indices, titles, e.getMessage() != null ? e.getMessage() : "Invalid regex");
        }
    }
}
