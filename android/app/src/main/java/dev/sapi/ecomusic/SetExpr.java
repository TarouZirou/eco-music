package dev.sapi.ecomusic;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Set-logic expression parser and evaluator for music links/playlists.
 * Operators (high to low precedence):
 *   ( ... )
 *   & / && / ∩  (Intersection)
 *   - / \       (Difference)
 *   ^           (Symmetric Difference / XOR)
 *   | / || / ∪  (Union)
 * Preserves '&' inside URL query strings such as ?v=abc&list=PL123.
 */
public final class SetExpr {
    public enum Op { ATOM, UNION, INTERSECT, DIFF, XOR }

    public final Op op;
    public final String raw;
    public final Urls.ParsedInput parsed;
    public final SetExpr left;
    public final SetExpr right;

    private SetExpr(String raw, Urls.ParsedInput parsed) {
        this.op = Op.ATOM;
        this.raw = raw;
        this.parsed = parsed;
        this.left = null;
        this.right = null;
    }

    private SetExpr(Op op, SetExpr left, SetExpr right) {
        this.op = op;
        this.raw = null;
        this.parsed = null;
        this.left = left;
        this.right = right;
    }

    public boolean isCompound() {
        return op != Op.ATOM;
    }

    public boolean isSingleTrack() {
        return op == Op.ATOM && parsed != null && parsed.isSingleTrack();
    }

    public String canonical() {
        switch (op) {
            case ATOM: return parsed.canonical;
            case UNION: return "(" + left.canonical() + ") | (" + right.canonical() + ")";
            case INTERSECT: return "(" + left.canonical() + ") & (" + right.canonical() + ")";
            case DIFF: return "(" + left.canonical() + ") - (" + right.canonical() + ")";
            case XOR: return "(" + left.canonical() + ") ^ (" + right.canonical() + ")";
            default: return "";
        }
    }

    private enum TokKind { LPAREN, RPAREN, UNION, INTERSECT, DIFF, XOR, ATOM }

    private static final class Token {
        final TokKind kind;
        final String text;
        Token(TokKind kind, String text) { this.kind = kind; this.text = text; }
    }

    public static SetExpr parse(String input) {
        if (input == null) throw new IllegalArgumentException("Empty input");
        String trimmed = input.trim();
        if (trimmed.isEmpty()) throw new IllegalArgumentException("Empty input");

        // Single Android SAF content:// URI may contain spaces, '-', '&', or parentheses in document IDs.
        if (trimmed.startsWith("content://") && !trimmed.contains(" | ") && !trimmed.contains(" & ")) {
            try {
                Urls.ParsedInput single = Urls.classifyInput(trimmed);
                return new SetExpr(trimmed, single);
            } catch (IllegalArgumentException ignored) { }
        }

        if (!trimmed.startsWith("(") && !containsOperator(trimmed)) {
            try {
                Urls.ParsedInput single = Urls.classifyInput(trimmed);
                return new SetExpr(trimmed, single);
            } catch (IllegalArgumentException ignored) {
                // Fall through to expression parser for error reporting
            }
        }

        List<Token> tokens = tokenize(trimmed);
        if (tokens.isEmpty()) throw new IllegalArgumentException("Empty expression");
        int[] pos = new int[]{0};
        SetExpr expr = parseUnion(tokens, pos);
        if (pos[0] != tokens.size()) {
            throw new IllegalArgumentException("Malformed expression");
        }
        return expr;
    }

    private static boolean containsOperator(String s) {
        return s.indexOf('|') >= 0
            || s.indexOf('∪') >= 0
            || s.indexOf('∩') >= 0
            || s.indexOf('^') >= 0
            || s.indexOf('\\') >= 0
            || s.contains("&&")
            || s.contains(" & ")
            || s.contains(" - ")
            || s.contains(")&")
            || s.contains("&(");
    }

    private static final int MAX_PAREN_DEPTH = 32;

    private static List<Token> tokenize(String s) {
        List<Token> tokens = new ArrayList<>();
        int len = s.length();
        int i = 0;
        int depth = 0;

        while (i < len) {
            char c = s.charAt(i);
            if (Character.isWhitespace(c)) {
                i++;
                continue;
            }
            if (c == '(') {
                depth++;
                if (depth > MAX_PAREN_DEPTH) {
                    throw new IllegalArgumentException("Parenthesis nesting too deep");
                }
                tokens.add(new Token(TokKind.LPAREN, "("));
                i++;
                continue;
            }
            if (c == ')') {
                if (depth == 0) throw new IllegalArgumentException("Unexpected ')'");
                depth--;
                tokens.add(new Token(TokKind.RPAREN, ")"));
                i++;
                continue;
            }
            if (c == '|') {
                i += (i + 1 < len && s.charAt(i + 1) == '|') ? 2 : 1;
                tokens.add(new Token(TokKind.UNION, "|"));
                continue;
            }
            if (c == '∪') {
                tokens.add(new Token(TokKind.UNION, "|"));
                i++;
                continue;
            }
            if (c == '∩') {
                tokens.add(new Token(TokKind.INTERSECT, "&"));
                i++;
                continue;
            }
            if (c == '&') {
                i += (i + 1 < len && s.charAt(i + 1) == '&') ? 2 : 1;
                tokens.add(new Token(TokKind.INTERSECT, "&"));
                continue;
            }
            if (c == '^') {
                tokens.add(new Token(TokKind.XOR, "^"));
                i++;
                continue;
            }
            if (c == '\\') {
                tokens.add(new Token(TokKind.DIFF, "-"));
                i++;
                continue;
            }
            if (c == '-' && !tokens.isEmpty()) {
                TokKind last = tokens.get(tokens.size() - 1).kind;
                if ((last == TokKind.ATOM || last == TokKind.RPAREN)
                    && (i + 1 >= len || Character.isWhitespace(s.charAt(i + 1)) || s.charAt(i + 1) == '(')) {
                    tokens.add(new Token(TokKind.DIFF, "-"));
                    i++;
                    continue;
                }
            }
            if (c == '"' || c == '\'') {
                char quote = c;
                i++;
                int start = i;
                while (i < len && s.charAt(i) != quote) i++;
                if (i >= len) throw new IllegalArgumentException("Unclosed quote");
                tokens.add(new Token(TokKind.ATOM, s.substring(start, i)));
                i++;
                continue;
            }
            StringBuilder atom = new StringBuilder();
            while (i < len) {
                char ch = s.charAt(i);
                if (Character.isWhitespace(ch)) break;
                if (ch == ')' && depth > 0) break;
                if (ch == '|' || ch == '∪' || ch == '∩' || ch == '^' || ch == '\\') break;
                if (ch == '&' && i + 1 < len && (s.charAt(i + 1) == '&' || s.charAt(i + 1) == '(')) break;
                atom.append(ch);
                i++;
            }
            if (atom.length() > 0) {
                tokens.add(new Token(TokKind.ATOM, atom.toString()));
            }
        }
        if (depth != 0) throw new IllegalArgumentException("Unclosed '('");
        return tokens;
    }

    private static SetExpr parseUnion(List<Token> tokens, int[] pos) {
        SetExpr left = parseXor(tokens, pos);
        while (pos[0] < tokens.size() && tokens.get(pos[0]).kind == TokKind.UNION) {
            pos[0]++;
            left = new SetExpr(Op.UNION, left, parseXor(tokens, pos));
        }
        return left;
    }

    private static SetExpr parseXor(List<Token> tokens, int[] pos) {
        SetExpr left = parseDiff(tokens, pos);
        while (pos[0] < tokens.size() && tokens.get(pos[0]).kind == TokKind.XOR) {
            pos[0]++;
            left = new SetExpr(Op.XOR, left, parseDiff(tokens, pos));
        }
        return left;
    }

    private static SetExpr parseDiff(List<Token> tokens, int[] pos) {
        SetExpr left = parseIntersect(tokens, pos);
        while (pos[0] < tokens.size() && tokens.get(pos[0]).kind == TokKind.DIFF) {
            pos[0]++;
            left = new SetExpr(Op.DIFF, left, parseIntersect(tokens, pos));
        }
        return left;
    }

    private static SetExpr parseIntersect(List<Token> tokens, int[] pos) {
        SetExpr left = parsePrimary(tokens, pos);
        while (pos[0] < tokens.size() && tokens.get(pos[0]).kind == TokKind.INTERSECT) {
            pos[0]++;
            left = new SetExpr(Op.INTERSECT, left, parsePrimary(tokens, pos));
        }
        return left;
    }

    private static SetExpr parsePrimary(List<Token> tokens, int[] pos) {
        if (pos[0] >= tokens.size()) throw new IllegalArgumentException("Expected link");
        Token tok = tokens.get(pos[0]);
        if (tok.kind == TokKind.LPAREN) {
            pos[0]++;
            SetExpr inner = parseUnion(tokens, pos);
            if (pos[0] >= tokens.size() || tokens.get(pos[0]).kind != TokKind.RPAREN) {
                throw new IllegalArgumentException("Missing ')'");
            }
            pos[0]++;
            return inner;
        }
        if (tok.kind == TokKind.ATOM) {
            pos[0]++;
            return new SetExpr(tok.text, Urls.classifyInput(tok.text));
        }
        throw new IllegalArgumentException("Unexpected operator");
    }

    // ---- Track set operations with cross-platform normalized matching ----

    public static List<Extractor.Track> evalUnion(List<Extractor.Track> left, List<Extractor.Track> right) {
        Set<String> seen = new HashSet<>();
        List<Extractor.Track> out = new ArrayList<>(left.size() + right.size());
        for (Extractor.Track t : left) addUnique(t, seen, out);
        for (Extractor.Track t : right) addUnique(t, seen, out);
        return out;
    }

    public static List<Extractor.Track> evalIntersect(List<Extractor.Track> left, List<Extractor.Track> right) {
        Set<String> rightKeys = new HashSet<>();
        for (Extractor.Track t : right) rightKeys.addAll(trackFingerprints(t));
        Set<String> emitted = new HashSet<>();
        List<Extractor.Track> out = new ArrayList<>();
        for (Extractor.Track t : left) {
            List<String> fps = trackFingerprints(t);
            if (containsAny(rightKeys, fps) && !containsAny(emitted, fps)) {
                emitted.addAll(fps);
                out.add(t);
            }
        }
        return out;
    }

    public static List<Extractor.Track> evalDiff(List<Extractor.Track> left, List<Extractor.Track> right) {
        Set<String> rightKeys = new HashSet<>();
        for (Extractor.Track t : right) rightKeys.addAll(trackFingerprints(t));
        Set<String> emitted = new HashSet<>();
        List<Extractor.Track> out = new ArrayList<>();
        for (Extractor.Track t : left) {
            List<String> fps = trackFingerprints(t);
            if (!containsAny(rightKeys, fps) && !containsAny(emitted, fps)) {
                emitted.addAll(fps);
                out.add(t);
            }
        }
        return out;
    }

    public static List<Extractor.Track> evalXor(List<Extractor.Track> left, List<Extractor.Track> right) {
        Set<String> leftKeys = new HashSet<>();
        for (Extractor.Track t : left) leftKeys.addAll(trackFingerprints(t));
        Set<String> rightKeys = new HashSet<>();
        for (Extractor.Track t : right) rightKeys.addAll(trackFingerprints(t));
        Set<String> emitted = new HashSet<>();
        List<Extractor.Track> out = new ArrayList<>();
        for (Extractor.Track t : left) {
            List<String> fps = trackFingerprints(t);
            if (!containsAny(rightKeys, fps) && !containsAny(emitted, fps)) {
                emitted.addAll(fps);
                out.add(t);
            }
        }
        for (Extractor.Track t : right) {
            List<String> fps = trackFingerprints(t);
            if (!containsAny(leftKeys, fps) && !containsAny(emitted, fps)) {
                emitted.addAll(fps);
                out.add(t);
            }
        }
        return out;
    }

    private static void addUnique(Extractor.Track t, Set<String> seen, List<Extractor.Track> out) {
        List<String> fps = trackFingerprints(t);
        if (!containsAny(seen, fps)) {
            seen.addAll(fps);
            out.add(t);
        }
    }

    private static boolean containsAny(Set<String> set, List<String> keys) {
        for (String k : keys) {
            if (set.contains(k)) return true;
        }
        return false;
    }

    static List<String> trackFingerprints(Extractor.Track t) {
        List<String> keys = new ArrayList<>(4);
        if (t.url != null && !t.url.isEmpty()) keys.add("k:" + t.url);
        String normDisplay = normalizeText(t.title);
        if (!normDisplay.isEmpty()) keys.add("t:" + normDisplay);
        String[] pair = splitArtistTitle(t.title);
        if (pair != null) {
            String na = normalizeText(pair[0]);
            String nb = normalizeText(pair[1]);
            if (!na.isEmpty() && !nb.isEmpty()) {
                keys.add("p:" + na + "|" + nb);
                keys.add("p:" + nb + "|" + na);
            }
        }
        if (t.artist != null && !t.artist.isEmpty() && t.searchTitle != null && !t.searchTitle.isEmpty()) {
            String na = normalizeText(t.artist);
            String nt = normalizeText(t.searchTitle);
            if (!na.isEmpty() && !nt.isEmpty()) {
                keys.add("p:" + na + "|" + nt);
                keys.add("p:" + nt + "|" + na);
                keys.add("t:" + na + " " + nt);
            }
        }
        return keys;
    }

    private static String[] splitArtistTitle(String raw) {
        if (raw == null) return null;
        for (String sep : new String[]{" - ", " – ", " — ", " / "}) {
            int idx = raw.indexOf(sep);
            if (idx > 0) {
                return new String[]{raw.substring(0, idx).trim(), raw.substring(idx + sep.length()).trim()};
            }
        }
        return null;
    }

    public static String normalizeText(String raw) {
        if (raw == null) return "";
        String lower = raw.toLowerCase(Locale.ROOT);
        StringBuilder stripped = new StringBuilder(lower.length());
        StringBuilder parenBuf = new StringBuilder();
        int depth = 0;
        for (int i = 0; i < lower.length(); i++) {
            char ch = lower.charAt(i);
            if (ch == '(' || ch == '[' || ch == '【' || ch == '（') {
                if (depth == 0) parenBuf.setLength(0);
                else parenBuf.append(ch);
                depth++;
            } else if (ch == ')' || ch == ']' || ch == '】' || ch == '）') {
                if (depth > 0) {
                    depth--;
                    if (depth == 0) {
                        if (!isNoiseTag(parenBuf.toString())) {
                            stripped.append(' ').append(parenBuf).append(' ');
                        }
                        parenBuf.setLength(0);
                    } else {
                        parenBuf.append(ch);
                    }
                }
            } else if (depth > 0) {
                parenBuf.append(ch);
            } else {
                stripped.append(ch);
            }
        }
        if (parenBuf.length() > 0) stripped.append(' ').append(parenBuf);

        StringBuilder out = new StringBuilder(stripped.length());
        boolean prevSpace = true;
        for (int i = 0; i < stripped.length(); i++) {
            char ch = stripped.charAt(i);
            if (Character.isLetterOrDigit(ch)) {
                out.append(ch);
                prevSpace = false;
            } else if (!prevSpace) {
                out.append(' ');
                prevSpace = true;
            }
        }
        return out.toString().trim();
    }

    private static boolean isNoiseTag(String tag) {
        String t = tag.trim();
        return t.contains("official") || t.contains("audio") || t.contains("video")
            || t.contains("lyric") || t.contains("remaster") || t.contains("topic")
            || t.equals("mv") || t.equals("pv") || t.equals("hd") || t.equals("hq")
            || t.equals("4k") || t.equals("full") || t.equals("explicit");
    }
}
