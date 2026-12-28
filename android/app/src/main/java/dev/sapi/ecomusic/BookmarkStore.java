package dev.sapi.ecomusic;

import android.content.Context;
import android.content.SharedPreferences;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Persistence layer for Eco Music settings and saved playlist bookmarks (SharedPreferences).
 */
public final class BookmarkStore {
    public static final int MAX_BOOKMARKS = 200;

    private final SharedPreferences prefs;
    private JSONArray bookmarks;

    public BookmarkStore(Context ctx) {
        this.prefs = ctx.getSharedPreferences("eco", Context.MODE_PRIVATE);
        try {
            this.bookmarks = new JSONArray(prefs.getString("playlists", "[]"));
        } catch (Exception e) {
            this.bookmarks = new JSONArray();
        }
    }

    public I18n.Lang loadLanguage() {
        I18n.Lang saved = I18n.Lang.fromCode(prefs.getString("lang", null));
        return saved != null ? saved : I18n.Lang.detectSystem();
    }

    public void saveLanguage(I18n.Lang lang) {
        prefs.edit().putString("lang", lang.name()).apply();
    }

    public boolean loadShuffle() {
        return prefs.getBoolean("shuffle", true);
    }

    public void saveShuffle(boolean shuffle) {
        prefs.edit().putBoolean("shuffle", shuffle).apply();
    }

    public int loadRepeatMode(int repOff, int repAll) {
        return prefs.getInt("repeat_mode", prefs.getBoolean("repeat", false) ? repAll : repOff);
    }

    public void saveRepeatMode(int mode) {
        prefs.edit().putInt("repeat_mode", mode).apply();
    }

    public float loadVolume() {
        return Math.max(0f, Math.min(1f, prefs.getFloat("volume", 0.70f)));
    }

    public void saveVolume(float volume) {
        prefs.edit().putFloat("volume", volume).apply();
    }

    public String loadLastUrl() {
        return prefs.getString("last_url", "");
    }

    public void saveLastUrl(String url) {
        prefs.edit().putString("last_url", url == null ? "" : url).apply();
    }

    public List<String> bookmarkTitles(String placeholder) {
        List<String> names = new ArrayList<>(bookmarks.length() + 1);
        names.add(placeholder);
        for (int i = 0; i < bookmarks.length(); i++) {
            JSONObject obj = bookmarks.optJSONObject(i);
            if (obj != null) names.add(obj.optString("title"));
        }
        return names;
    }

    public String urlAt(int bookmarkIndex) {
        if (bookmarkIndex < 0 || bookmarkIndex >= bookmarks.length()) return null;
        JSONObject row = bookmarks.optJSONObject(bookmarkIndex);
        return row != null ? row.optString("url", null) : null;
    }

    /** Saves or updates a bookmark. Returns false if the 200-bookmark cap is exceeded. */
    public boolean saveBookmark(String title, String canonicalUrl) {
        try {
            JSONArray fresh = new JSONArray();
            for (int i = 0; i < bookmarks.length(); i++) {
                JSONObject row = bookmarks.getJSONObject(i);
                if (!canonicalUrl.equals(row.getString("url"))) {
                    fresh.put(row);
                }
            }
            if (fresh.length() >= MAX_BOOKMARKS) {
                return false;
            }
            fresh.put(new JSONObject().put("title", title).put("url", canonicalUrl));
            bookmarks = fresh;
            persist();
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    public boolean removeBookmark(int bookmarkIndex) {
        if (bookmarkIndex < 0 || bookmarkIndex >= bookmarks.length()) return false;
        bookmarks.remove(bookmarkIndex);
        persist();
        return true;
    }

    private void persist() {
        prefs.edit().putString("playlists", bookmarks.toString()).apply();
    }
}
