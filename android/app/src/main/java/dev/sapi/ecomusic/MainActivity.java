package dev.sapi.ecomusic;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ComponentName;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.widget.*;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.session.MediaController;
import androidx.media3.session.SessionCommand;
import androidx.media3.session.SessionToken;
import com.google.common.util.concurrent.ListenableFuture;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.regex.Pattern;
import okhttp3.Request;
import okhttp3.Response;
import org.json.JSONArray;
import org.json.JSONObject;

public final class MainActivity extends Activity {
    private static final int MAX_THUMB_BYTES = 512 * 1024;
    private static final int REQ_OPEN_FILE = 101;
    private static final int REQ_OPEN_FOLDER = 102;

    // 4-state RepeatMode: 0=Off, 1=All, 2=One, 3=A-B Loop
    private static final int REP_OFF = 0;
    private static final int REP_ALL = 1;
    private static final int REP_ONE = 2;
    private static final int REP_AB = 3;

    private enum StatusKind {
        READY, LOADING, LOADING_MORE, FETCHING_AUDIO, PLAYING, BUFFERING, PAUSED,
        STOPPED, ERROR_RETRY, ERROR_STOPPED, LOADED, SAVED, RAW
    }

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final ExecutorService thumbWorker = Executors.newSingleThreadExecutor();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private ListenableFuture<MediaController> future;
    private MediaController controller;

    private I18n.Lang lang = I18n.Lang.JA;
    private TextView headerCountView, statusView, nowView, clockView, volPctView, searchMetaView;
    private Spinner savedView, langSpinner;
    private EditText urlInput, searchInput;
    private Button loadButton, localButton, saveButton, removeButton, caseButton, clearSearchButton, moreSearchButton;
    private TextView chipA, chipB, chipClearAb;
    private IconButtonView playBtn, prevBtn, playPauseBtn, nextBtn, stopBtn, shuffleBtn, repeatBtn, muteBtn;
    private SeekBar volumeBar;
    private AbSeekBarView seekBar;
    private ImageView thumbnailView;
    private ListView list;

    private final List<Extractor.Track> tracks = new ArrayList<>();
    private final List<Integer> filteredIndices = new ArrayList<>();
    private final List<String> displayTitles = new ArrayList<>();
    private ArrayAdapter<String> listAdapter;

    private Extractor.PageCursor nextCursor = null;
    private int totalHint = -1;
    private boolean loadingMore = false;
    private boolean stickToBottomOnAppend = false;
    private boolean busy = false;
    private boolean autoplayAfterLoad = false;
    private int loadGeneration = 0;

    private boolean shuffleOn = true;
    private int repeatMode = REP_OFF;
    private float volume = 0.70f;
    private float preMuteVolume = 0.70f;
    private long abStartMs = -1;
    private long abEndMs = -1;
    private String lastMediaId = null;

    private boolean searchCaseSensitive = false;
    private String searchError = null;
    private boolean suppressUrlWatcher = false;
    private boolean suppressLangSelect = false;

    private JSONArray bookmarks;
    private SharedPreferences prefs;
    private String loadedUrl = "", loadedTitle = "";
    private String currentThumbUrl = null;
    private Future<?> thumbTask = null;
    private int thumbGeneration = 0;

    private StatusKind statusKind = StatusKind.READY;
    private String statusRaw = "";

    private final Runnable progressTick = new Runnable() {
        @Override public void run() {
            if (controller != null && controller.getMediaItemCount() > 0) {
                long pos = Math.max(0, controller.getCurrentPosition());
                long dur = Math.max(0, controller.getDuration());
                seekBar.setProgress(pos, dur);
                clockView.setText(fmtClock(seekBar.getDisplayPositionMs()) + " / " + fmtClock(dur));
                if (controller.isPlaying()) {
                    uiHandler.postDelayed(this, 400);
                }
            }
        }
    };

    private final Player.Listener listener = new Player.Listener() {
        @Override public void onEvents(Player p, Player.Events events) { renderPlayer(); }
        @Override public void onPlayerError(PlaybackException e) {
            setStatus(StatusKind.ERROR_RETRY, "");
        }
    };

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        prefs = getSharedPreferences("eco", MODE_PRIVATE);
        I18n.Lang savedLang = I18n.Lang.fromCode(prefs.getString("lang", null));
        lang = savedLang != null ? savedLang : I18n.Lang.detectSystem();
        shuffleOn = prefs.getBoolean("shuffle", true);
        repeatMode = prefs.getInt("repeat_mode", prefs.getBoolean("repeat", false) ? REP_ALL : REP_OFF);
        volume = Math.max(0f, Math.min(1f, prefs.getFloat("volume", 0.70f)));
        preMuteVolume = volume > 0.01f ? volume : 0.70f;
        try { bookmarks = new JSONArray(prefs.getString("playlists", "[]")); }
        catch (Exception e) { bookmarks = new JSONArray(); }

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(0xFF111A17);
        root.setPadding(dp(12), dp(10), dp(12), dp(8));
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) {
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                var bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime());
                v.setPadding(dp(12) + bars.left, dp(10) + bars.top, dp(12) + bars.right, dp(8) + bars.bottom);
                return insets;
            });
        }

        // 1. Header bar (Title + track count + 9-language switcher)
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setBackgroundColor(0xFF0A246A);
        header.setPadding(dp(8), dp(4), dp(6), dp(4));
        root.addView(header);

        TextView titleView = new TextView(this);
        titleView.setText("Eco Music");
        titleView.setTextColor(0xFFFFFFFF);
        titleView.setTextSize(17);
        titleView.setTypeface(Typeface.DEFAULT_BOLD);
        header.addView(titleView);

        headerCountView = new TextView(this);
        headerCountView.setTextColor(0xFFD8E6FF);
        headerCountView.setTextSize(12);
        headerCountView.setTypeface(Typeface.MONOSPACE);
        headerCountView.setGravity(Gravity.END);
        headerCountView.setPadding(dp(8), 0, dp(8), 0);
        header.addView(headerCountView, new LinearLayout.LayoutParams(0, -2, 1));

        langSpinner = new Spinner(this);
        I18n.Lang[] allLangs = I18n.Lang.values();
        String[] langNames = new String[allLangs.length];
        for (int i = 0; i < allLangs.length; i++) langNames[i] = allLangs[i].shortCode;
        ArrayAdapter<String> langAdapter = new ArrayAdapter<>(this, android.R.layout.simple_spinner_item, langNames);
        langAdapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        langSpinner.setAdapter(langAdapter);
        suppressLangSelect = true;
        langSpinner.setSelection(lang.ordinal());
        suppressLangSelect = false;
        langSpinner.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override public void onNothingSelected(AdapterView<?> p) { }
            @Override public void onItemSelected(AdapterView<?> p, View v, int pos, long id) {
                if (suppressLangSelect) return;
                I18n.Lang picked = I18n.Lang.values()[pos];
                if (picked != lang) {
                    lang = picked;
                    prefs.edit().putString("lang", lang.name()).apply();
                    applyLanguage();
                }
            }
        });
        header.addView(langSpinner);

        // 2. Bookmarks spinner
        savedView = new Spinner(this);
        root.addView(savedView);
        savedView.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override public void onNothingSelected(AdapterView<?> p) { }
            @Override public void onItemSelected(AdapterView<?> p, View v, int pos, long id) {
                if (pos > 0) {
                    JSONObject row = bookmarks.optJSONObject(pos - 1);
                    if (row != null) {
                        setUrlQuietly(row.optString("url"));
                        loadWithAutoplay(false);
                    }
                }
            }
        });

        // 3. URL / Set-expression input (auto-plays on paste!)
        urlInput = new EditText(this);
        urlInput.setSingleLine(true);
        urlInput.setTextSize(13);
        urlInput.setTextColor(0xFFE2F2E6);
        urlInput.setHintTextColor(0xFF7B9488);
        setUrlQuietly(prefs.getString("last_url", ""));
        urlInput.addTextChangedListener(new TextWatcher() {
            private int beforeLen = 0;
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) { beforeLen = s.length(); }
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) { }
            @Override public void afterTextChanged(Editable s) {
                if (suppressUrlWatcher || busy) return;
                String text = s.toString().trim();
                if (text.length() - beforeLen >= 8) {
                    try {
                        SetExpr expr = SetExpr.parse(text);
                        if (!expr.isCompound() || beforeLen == 0) {
                            loadWithAutoplay(true);
                        }
                    } catch (Exception ignored) { }
                }
            }
        });
        root.addView(urlInput);

        // 4. Action row: Load / Local / Save / Delete
        LinearLayout actions = row(root);
        loadButton = button(actions, "", () -> loadWithAutoplay(false));
        localButton = button(actions, "", this::openLocalPicker);
        saveButton = button(actions, "", this::saveBookmark);
        removeButton = button(actions, "", this::removeBookmark);

        // 5. PCRE Regex search row
        LinearLayout searchRow = row(root);
        searchRow.setGravity(Gravity.CENTER_VERTICAL);
        searchInput = new EditText(this);
        searchInput.setSingleLine(true);
        searchInput.setTextSize(12);
        searchInput.setTextColor(0xFFE2F2E6);
        searchInput.setHintTextColor(0xFF7B9488);
        searchInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) { }
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) { }
            @Override public void afterTextChanged(Editable s) { rebuildFilter(); }
        });
        searchRow.addView(searchInput, new LinearLayout.LayoutParams(0, -2, 1));

        caseButton = compactButton(searchRow, "Aa", () -> {
            searchCaseSensitive = !searchCaseSensitive;
            caseButton.setTextColor(searchCaseSensitive ? 0xFF4EE068 : 0xFFE2F2E6);
            rebuildFilter();
        });
        clearSearchButton = compactButton(searchRow, "×", () -> {
            searchInput.setText("");
            rebuildFilter();
        });
        clearSearchButton.setVisibility(View.GONE);
        moreSearchButton = compactButton(searchRow, "+100", () -> loadMore(false));
        moreSearchButton.setVisibility(View.GONE);

        searchMetaView = new TextView(this);
        searchMetaView.setTypeface(Typeface.MONOSPACE);
        searchMetaView.setTextSize(11);
        searchMetaView.setTextColor(0xFF98B0A4);
        searchMetaView.setPadding(dp(4), 0, dp(2), 0);
        searchMetaView.setText("PCRE");
        searchRow.addView(searchMetaView);

        // 6. Track ListView (100-item incremental + continuous bottom-scroll chaining)
        list = new ListView(this);
        list.setChoiceMode(ListView.CHOICE_MODE_SINGLE);
        listAdapter = new ArrayAdapter<>(this, android.R.layout.simple_list_item_1, displayTitles);
        list.setAdapter(listAdapter);
        root.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        list.setOnItemClickListener((p, v, pos, id) -> {
            int realIdx = isSearchActive() && pos < filteredIndices.size() ? filteredIndices.get(pos) : pos;
            play(realIdx);
        });
        list.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView view, int scrollState) { }
            @Override public void onScroll(AbsListView view, int firstVisible, int visibleCount, int totalCount) {
                if (isSearchActive() || totalCount <= 0) return;
                int lastVisible = firstVisible + visibleCount;
                boolean atVeryBottom = lastVisible >= totalCount;
                boolean nearBottom = lastVisible + 5 >= totalCount;
                if (loadingMore && lastVisible < totalCount - 3) {
                    stickToBottomOnAppend = false;
                }
                if (nextCursor != null && !loadingMore && !busy && nearBottom) {
                    loadMore(atVeryBottom);
                }
            }
        });

        // 7. Transport symbol buttons row (Play, Prev, Play/Pause, Next, Stop, Shuffle, Repeat)
        LinearLayout transport = row(root);
        transport.setPadding(0, dp(4), 0, dp(4));
        playBtn = iconBtn(transport, IconButtonView.Icon.PLAY, () -> play(-1));
        playBtn.setEnabled(false);
        prevBtn = iconBtn(transport, IconButtonView.Icon.PREV, () -> { if (controller != null) controller.seekToPreviousMediaItem(); });
        playPauseBtn = iconBtn(transport, IconButtonView.Icon.PLAY_PAUSE, this::togglePlayPause);
        nextBtn = iconBtn(transport, IconButtonView.Icon.NEXT, () -> { if (controller != null) controller.seekToNextMediaItem(); });
        stopBtn = iconBtn(transport, IconButtonView.Icon.STOP, this::stopPlayback);
        shuffleBtn = iconBtn(transport, IconButtonView.Icon.SHUFFLE, () -> {
            shuffleOn = !shuffleOn;
            prefs.edit().putBoolean("shuffle", shuffleOn).apply();
            shuffleBtn.setActive(shuffleOn);
        });
        shuffleBtn.setActive(shuffleOn);
        repeatBtn = iconBtn(transport, IconButtonView.Icon.REPEAT, this::cycleRepeatMode);
        updateRepeatButtonUi();

        // 8. Volume row (Mute symbol + slider + %)
        LinearLayout volRow = row(root);
        volRow.setGravity(Gravity.CENTER_VERTICAL);
        muteBtn = new IconButtonView(this, volume <= 0.001f ? IconButtonView.Icon.VOL_MUTE : IconButtonView.Icon.VOL_HIGH);
        muteBtn.setOnClickListener(v -> toggleMute());
        volRow.addView(muteBtn, new LinearLayout.LayoutParams(dp(36), dp(28)));

        volumeBar = new SeekBar(this);
        volumeBar.setMax(100);
        volumeBar.setProgress(Math.round(volume * 100f));
        volumeBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int progress, boolean fromUser) {
                if (!fromUser) return;
                volume = progress / 100f;
                if (volume > 0.01f) preMuteVolume = volume;
                applyVolumeUiAndPlayer();
                prefs.edit().putFloat("volume", volume).apply();
            }
            @Override public void onStartTrackingTouch(SeekBar sb) { }
            @Override public void onStopTrackingTouch(SeekBar sb) { }
        });
        volRow.addView(volumeBar, new LinearLayout.LayoutParams(0, -2, 1));

        volPctView = new TextView(this);
        volPctView.setTypeface(Typeface.MONOSPACE);
        volPctView.setTextSize(12);
        volPctView.setTextColor(0xFF98B0A4);
        volPctView.setPadding(dp(4), 0, 0, 0);
        volRow.addView(volPctView);
        applyVolumeUiAndPlayer();

        // 9. Now Playing LCD card (Thumbnail + Title + Clock/A-B chips + AbSeekBarView)
        LinearLayout lcdCard = new LinearLayout(this);
        lcdCard.setOrientation(LinearLayout.HORIZONTAL);
        lcdCard.setGravity(Gravity.CENTER_VERTICAL);
        lcdCard.setBackgroundColor(0xFF141B16);
        lcdCard.setPadding(dp(6), dp(6), dp(6), dp(6));
        root.addView(lcdCard);

        thumbnailView = new ImageView(this);
        thumbnailView.setScaleType(ImageView.ScaleType.CENTER_CROP);
        thumbnailView.setVisibility(View.GONE);
        LinearLayout.LayoutParams thumbParams = new LinearLayout.LayoutParams(dp(88), dp(50));
        thumbParams.setMargins(0, 0, dp(8), 0);
        lcdCard.addView(thumbnailView, thumbParams);

        LinearLayout lcdCol = new LinearLayout(this);
        lcdCol.setOrientation(LinearLayout.VERTICAL);
        lcdCard.addView(lcdCol, new LinearLayout.LayoutParams(0, -2, 1));

        nowView = new TextView(this);
        nowView.setTextColor(0xFFE2F2E6);
        nowView.setTextSize(14);
        nowView.setSingleLine(true);
        nowView.setEllipsize(TextUtils.TruncateAt.END);
        lcdCol.addView(nowView);

        LinearLayout clockRow = new LinearLayout(this);
        clockRow.setOrientation(LinearLayout.HORIZONTAL);
        clockRow.setGravity(Gravity.CENTER_VERTICAL);
        lcdCol.addView(clockRow);

        clockView = new TextView(this);
        clockView.setText("0:00 / 0:00");
        clockView.setTextColor(0xFF4EE068);
        clockView.setTextSize(12);
        clockView.setTypeface(Typeface.MONOSPACE);
        clockRow.addView(clockView, new LinearLayout.LayoutParams(0, -2, 1));

        chipA = abChip(clockRow, "A", AbSeekBarView.COL_AB_START, () -> setAbPointAtCurrent(true));
        chipB = abChip(clockRow, "B", AbSeekBarView.COL_AB_END, () -> setAbPointAtCurrent(false));
        chipClearAb = abChip(clockRow, "×", 0xFFE2F2E6, this::clearAbLoop);
        chipClearAb.setVisibility(View.GONE);

        seekBar = new AbSeekBarView(this);
        seekBar.setListener(new AbSeekBarView.Listener() {
            @Override public void onSeek(long targetMs) {
                if (controller != null) controller.seekTo(targetMs);
            }
            @Override public void onAbChanged(long startMs, long endMs) {
                abStartMs = startMs;
                abEndMs = endMs;
                onAbRangeUpdated();
            }
        });
        LinearLayout.LayoutParams sbParams = new LinearLayout.LayoutParams(-1, dp(22));
        sbParams.topMargin = dp(4);
        lcdCol.addView(seekBar, sbParams);

        // 10. Status bar
        statusView = new TextView(this);
        statusView.setTextSize(11);
        statusView.setTextColor(0xFF98B0A4);
        statusView.setSingleLine(true);
        statusView.setEllipsize(TextUtils.TruncateAt.END);
        statusView.setPadding(dp(2), dp(4), dp(2), 0);
        root.addView(statusView);

        applyLanguage();
        acceptShare(getIntent());
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 1);
        }
    }

    @Override protected void onStart() {
        super.onStart();
        future = new MediaController.Builder(this, new SessionToken(this, new ComponentName(this, PlaybackService.class))).buildAsync();
        final ListenableFuture<MediaController> connecting = future;
        future.addListener(() -> {
            if (future != connecting || isDestroyed()) return;
            try {
                controller = connecting.get();
                controller.addListener(listener);
                controller.setVolume(volume);
                applyPlayerRepeatMode();
                playBtn.setEnabled(!tracks.isEmpty());
                renderPlayer();
            } catch (Exception e) {
                setStatus(StatusKind.RAW, tr().errService);
            }
        }, this::runOnUiThread);
    }

    @Override protected void onStop() {
        uiHandler.removeCallbacks(progressTick);
        if (controller != null) controller.removeListener(listener);
        if (future != null) MediaController.releaseFuture(future);
        future = null;
        controller = null;
        playBtn.setEnabled(false);
        clearThumbnail();
        super.onStop();
    }

    @Override protected void onDestroy() {
        uiHandler.removeCallbacksAndMessages(null);
        clearThumbnail();
        worker.shutdownNow();
        thumbWorker.shutdownNow();
        super.onDestroy();
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        acceptShare(intent);
    }

    @Override protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (resultCode != RESULT_OK || data == null || data.getData() == null) return;
        Uri uri = data.getData();
        try {
            int flags = data.getFlags() & Intent.FLAG_GRANT_READ_URI_PERMISSION;
            if (flags != 0) getContentResolver().takePersistableUriPermission(uri, flags);
        } catch (Exception ignored) { }
        if (requestCode == REQ_OPEN_FILE || requestCode == REQ_OPEN_FOLDER) {
            setUrlQuietly(uri.toString());
            loadWithAutoplay(true);
        }
    }

    private I18n.Strings tr() { return I18n.of(lang); }

    private void applyLanguage() {
        I18n.Strings s = tr();
        urlInput.setHint(s.urlHint);
        loadButton.setText(s.btnLoad);
        localButton.setText(s.btnLocal);
        saveButton.setText(s.btnSave);
        removeButton.setText(s.btnRemove);
        searchInput.setHint(s.searchHint);
        refreshBookmarks();
        updateHeaderCount();
        renderStatusText();
        if (controller == null || controller.getMediaItemCount() == 0) {
            nowView.setText(s.nowPlaceholder);
        }
    }

    private void updateHeaderCount() {
        I18n.Strings s = tr();
        if (tracks.isEmpty()) {
            headerCountView.setText("AUDIO");
        } else if (totalHint > tracks.size()) {
            headerCountView.setText(tracks.size() + "/" + totalHint + s.tracksSuffix);
        } else if (nextCursor != null) {
            headerCountView.setText(tracks.size() + "+" + s.tracksSuffix);
        } else {
            headerCountView.setText(tracks.size() + s.tracksSuffix);
        }
    }

    private void setStatus(StatusKind kind, String raw) {
        this.statusKind = kind;
        this.statusRaw = raw == null ? "" : raw;
        renderStatusText();
    }

    private void renderStatusText() {
        I18n.Strings s = tr();
        switch (statusKind) {
            case READY: statusView.setText(s.statusReady); break;
            case LOADING: statusView.setText(s.statusLoading); break;
            case LOADING_MORE: statusView.setText(s.statusLoadingMore); break;
            case FETCHING_AUDIO: statusView.setText(s.statusFetchingAudio); break;
            case PLAYING: statusView.setText(s.statusPlaying); break;
            case BUFFERING: statusView.setText(s.statusBuffering); break;
            case PAUSED: statusView.setText(s.statusPaused); break;
            case STOPPED: statusView.setText(s.statusStopped); break;
            case ERROR_RETRY: statusView.setText(s.statusErrorRetry); break;
            case ERROR_STOPPED: statusView.setText(s.statusErrorStopped); break;
            case LOADED: statusView.setText(loadedTitle + " · " + tracks.size() + s.tracksSuffix); break;
            case SAVED: statusView.setText(s.statusSaved); break;
            case RAW: statusView.setText(statusRaw); break;
        }
    }

    private void setUrlQuietly(String value) {
        suppressUrlWatcher = true;
        urlInput.setText(value);
        suppressUrlWatcher = false;
    }

    private void acceptShare(Intent i) {
        if (!Intent.ACTION_SEND.equals(i.getAction())) return;
        String shared = i.getStringExtra(Intent.EXTRA_TEXT);
        if (shared == null) return;
        for (String tok : shared.split("\\s+")) {
            try {
                SetExpr e = SetExpr.parse(tok);
                setUrlQuietly(e.canonical());
                loadWithAutoplay(true);
                return;
            } catch (Exception ignored) { }
        }
        setStatus(StatusKind.RAW, tr().errNoSharedLink);
    }

    private void openLocalPicker() {
        I18n.Strings s = tr();
        new AlertDialog.Builder(this)
            .setTitle(s.localDialogTitle)
            .setItems(new String[]{s.localPickFile, s.localPickFolder}, (d, which) -> {
                if (which == 0) {
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    intent.setType("audio/*");
                    intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
                    startActivityForResult(intent, REQ_OPEN_FILE);
                } else {
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                    intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
                    startActivityForResult(intent, REQ_OPEN_FOLDER);
                }
            }).show();
    }

    private void loadWithAutoplay(boolean autoplay) {
        if (busy) return;
        String raw = urlInput.getText().toString().trim();
        SetExpr expr;
        try {
            expr = SetExpr.parse(raw);
        } catch (Exception e) {
            setStatus(StatusKind.RAW, tr().errInvalidInput);
            return;
        }
        autoplayAfterLoad = autoplay || expr.isSingleTrack();
        busy = true;
        loadingMore = false;
        stickToBottomOnAppend = false;
        nextCursor = null;
        totalHint = -1;
        loadButton.setEnabled(false);
        setStatus(StatusKind.LOADING, "");
        final int token = ++loadGeneration;
        prefs.edit().putString("last_url", expr.canonical()).apply();

        worker.submit(() -> {
            try {
                Extractor.LoadedSource result = Extractor.loadSource(getApplicationContext(), raw);
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    tracks.clear();
                    tracks.addAll(result.tracks);
                    loadedUrl = result.canonicalUrl;
                    loadedTitle = result.title;
                    nextCursor = result.nextCursor;
                    totalHint = result.totalHint;
                    busy = false;
                    loadButton.setEnabled(true);
                    playBtn.setEnabled(controller != null && !tracks.isEmpty());
                    rebuildFilter();
                    updateHeaderCount();
                    setStatus(StatusKind.LOADED, "");
                    if ((autoplayAfterLoad || result.isSingleTrack) && !tracks.isEmpty()) {
                        autoplayAfterLoad = false;
                        play(-1);
                    }
                });
            } catch (Exception e) {
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    busy = false;
                    autoplayAfterLoad = false;
                    loadButton.setEnabled(true);
                    setStatus(StatusKind.RAW, tr().errLoadFailed);
                });
            }
        });
    }

    private void loadMore(boolean atBottom) {
        if (busy || loadingMore || nextCursor == null) return;
        final Extractor.PageCursor cursor = nextCursor;
        nextCursor = null;
        loadingMore = true;
        stickToBottomOnAppend = atBottom;
        final int token = loadGeneration;
        if (controller == null || !controller.isPlaying()) {
            setStatus(StatusKind.LOADING_MORE, "");
        }
        worker.submit(() -> {
            try {
                Extractor.LoadedPage page = Extractor.loadNextPage(cursor);
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    loadingMore = false;
                    int added = page.tracks.size();
                    tracks.addAll(page.tracks);
                    nextCursor = page.nextCursor;
                    if (page.totalHint >= 0) totalHint = page.totalHint;
                    boolean shouldChain = stickToBottomOnAppend && added > 0;
                    stickToBottomOnAppend = false;
                    if (added > 0) {
                        rebuildFilter();
                        if (shouldChain && !isSearchActive() && !displayTitles.isEmpty()) {
                            list.setSelection(displayTitles.size() - 1);
                        }
                    }
                    updateHeaderCount();
                    if (controller == null || !controller.isPlaying()) {
                        setStatus(StatusKind.LOADED, "");
                    }
                    if (shouldChain && nextCursor != null) {
                        loadMore(true);
                    }
                });
            } catch (Exception e) {
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    loadingMore = false;
                    stickToBottomOnAppend = false;
                });
            }
        });
    }

    private boolean isSearchActive() {
        return searchInput != null && !searchInput.getText().toString().trim().isEmpty();
    }

    private void rebuildFilter() {
        filteredIndices.clear();
        displayTitles.clear();
        searchError = null;
        String q = searchInput == null ? "" : searchInput.getText().toString().trim();
        clearSearchButton.setVisibility(q.isEmpty() ? View.GONE : View.VISIBLE);
        if (q.isEmpty()) {
            for (Extractor.Track t : tracks) displayTitles.add(t.title);
            searchMetaView.setText("PCRE");
            searchMetaView.setTextColor(0xFF98B0A4);
            moreSearchButton.setVisibility(View.GONE);
        } else {
            try {
                int flags = Pattern.UNICODE_CASE | Pattern.UNICODE_CHARACTER_CLASS;
                if (!searchCaseSensitive) flags |= Pattern.CASE_INSENSITIVE;
                Pattern p = Pattern.compile(q, flags);
                for (int i = 0; i < tracks.size(); i++) {
                    if (p.matcher(tracks.get(i).title).find()) {
                        filteredIndices.add(i);
                        displayTitles.add(tracks.get(i).title);
                    }
                }
                searchMetaView.setText(filteredIndices.size() + "/" + tracks.size());
                searchMetaView.setTextColor(0xFF98B0A4);
                moreSearchButton.setVisibility(nextCursor != null && !loadingMore ? View.VISIBLE : View.GONE);
            } catch (Exception e) {
                searchError = e.getMessage();
                searchMetaView.setText("ERR");
                searchMetaView.setTextColor(0xFFEE4444);
                moreSearchButton.setVisibility(View.GONE);
            }
        }
        listAdapter.notifyDataSetChanged();
    }

    private void play(int selectedRealIndex) {
        if (controller == null || tracks.isEmpty()) return;
        List<Integer> pool = new ArrayList<>();
        if (isSearchActive() && searchError == null) {
            pool.addAll(filteredIndices);
        } else {
            for (int i = 0; i < tracks.size(); i++) pool.add(i);
        }
        if (pool.isEmpty()) return;

        int selPos = selectedRealIndex >= 0 ? pool.indexOf(selectedRealIndex) : -1;
        List<MediaItem> queue = new ArrayList<>(pool.size());
        for (int idx : pool) {
            Extractor.Track t = tracks.get(idx);
            MediaMetadata.Builder meta = new MediaMetadata.Builder()
                .setTitle(t.title).setArtist(loadedTitle);
            if (t.thumbnailUrl != null && Urls.isSafeHttpsUrl(t.thumbnailUrl)) {
                meta.setArtworkUri(Uri.parse(t.thumbnailUrl));
            }
            queue.add(new MediaItem.Builder()
                .setMediaId(t.url).setUri(t.url)
                .setMediaMetadata(meta.build()).build());
        }

        int start = selPos >= 0 ? selPos : 0;
        controller.setShuffleModeEnabled(false);
        clearAbLoop();
        applyPlayerRepeatMode();
        if (shuffleOn) {
            queue = QueueOrder.shuffled(queue, selPos, new java.util.Random());
            start = 0;
        }
        controller.setVolume(volume);
        controller.setMediaItems(queue, start, 0);
        controller.prepare();
        controller.play();
        setStatus(StatusKind.FETCHING_AUDIO, "");
    }

    private void togglePlayPause() {
        if (controller == null) return;
        if (controller.getPlayWhenReady()) {
            controller.pause();
        } else {
            if (controller.getPlaybackState() == Player.STATE_IDLE) controller.prepare();
            controller.play();
        }
    }

    private void stopPlayback() {
        if (controller == null) return;
        clearAbLoop();
        controller.pause();
        controller.stop();
        controller.clearMediaItems();
        clearThumbnail();
        seekBar.setProgress(0, 0);
        clockView.setText("0:00 / 0:00");
        nowView.setText(tr().nowPlaceholder);
        setStatus(StatusKind.STOPPED, "");
    }

    private void cycleRepeatMode() {
        repeatMode = (repeatMode + 1) % 4;
        prefs.edit().putInt("repeat_mode", repeatMode).apply();
        updateRepeatButtonUi();
        applyPlayerRepeatMode();
        syncAbLoopToService();
    }

    private void updateRepeatButtonUi() {
        switch (repeatMode) {
            case REP_ALL:
                repeatBtn.setIcon(IconButtonView.Icon.REPEAT);
                repeatBtn.setActive(true);
                break;
            case REP_ONE:
                repeatBtn.setIcon(IconButtonView.Icon.REPEAT_ONE);
                repeatBtn.setActive(true);
                break;
            case REP_AB:
                repeatBtn.setIcon(IconButtonView.Icon.REPEAT_AB);
                repeatBtn.setActive(true);
                break;
            default:
                repeatBtn.setIcon(IconButtonView.Icon.REPEAT);
                repeatBtn.setActive(false);
                break;
        }
    }

    private void applyPlayerRepeatMode() {
        if (controller == null) return;
        if (repeatMode == REP_ALL) controller.setRepeatMode(Player.REPEAT_MODE_ALL);
        else if (repeatMode == REP_ONE) controller.setRepeatMode(Player.REPEAT_MODE_ONE);
        else controller.setRepeatMode(Player.REPEAT_MODE_OFF);
    }

    private void setAbPointAtCurrent(boolean isStart) {
        if (controller == null || controller.getDuration() <= 500) return;
        long dur = controller.getDuration();
        long pos = Math.max(0, Math.min(dur, controller.getCurrentPosition()));
        if (isStart) {
            if (abEndMs >= 0 && pos >= abEndMs) {
                abStartMs = abEndMs;
                abEndMs = Math.min(dur, Math.max(pos, abEndMs + 500));
            } else {
                abStartMs = pos;
            }
        } else {
            if (abStartMs >= 0 && pos <= abStartMs) {
                abEndMs = Math.min(dur, Math.max(abStartMs, pos + 500));
                abStartMs = Math.max(0, Math.min(pos, abStartMs - 500));
            } else {
                abEndMs = pos;
            }
        }
        onAbRangeUpdated();
    }

    private void onAbRangeUpdated() {
        seekBar.setAbRange(abStartMs, abEndMs);
        chipA.setText(abStartMs >= 0 ? ("A " + fmtClock(abStartMs)) : "A");
        chipB.setText(abEndMs >= 0 ? ("B " + fmtClock(abEndMs)) : "B");
        chipClearAb.setVisibility((abStartMs >= 0 || abEndMs >= 0) ? View.VISIBLE : View.GONE);
        if (abStartMs >= 0 && abEndMs > abStartMs + 200 && repeatMode != REP_AB) {
            repeatMode = REP_AB;
            prefs.edit().putInt("repeat_mode", repeatMode).apply();
            updateRepeatButtonUi();
            applyPlayerRepeatMode();
        }
        syncAbLoopToService();
    }

    private void clearAbLoop() {
        abStartMs = -1;
        abEndMs = -1;
        seekBar.setAbRange(-1, -1);
        chipA.setText("A");
        chipB.setText("B");
        chipClearAb.setVisibility(View.GONE);
        syncAbLoopToService();
    }

    private void syncAbLoopToService() {
        if (controller == null) return;
        Bundle args = new Bundle();
        if (repeatMode == REP_AB && abStartMs >= 0 && abEndMs > abStartMs + 200) {
            args.putLong(PlaybackService.EXTRA_AB_START_MS, abStartMs);
            args.putLong(PlaybackService.EXTRA_AB_END_MS, abEndMs);
        } else {
            args.putLong(PlaybackService.EXTRA_AB_START_MS, -1);
            args.putLong(PlaybackService.EXTRA_AB_END_MS, -1);
        }
        controller.sendCustomCommand(new SessionCommand(PlaybackService.ACTION_SET_AB_LOOP, Bundle.EMPTY), args);
    }

    private void toggleMute() {
        if (volume > 0.001f) {
            preMuteVolume = volume;
            volume = 0f;
        } else {
            volume = preMuteVolume > 0.01f ? preMuteVolume : 0.70f;
        }
        volumeBar.setProgress(Math.round(volume * 100f));
        applyVolumeUiAndPlayer();
        prefs.edit().putFloat("volume", volume).apply();
    }

    private void applyVolumeUiAndPlayer() {
        boolean muted = volume <= 0.001f;
        muteBtn.setIcon(muted ? IconButtonView.Icon.VOL_MUTE : IconButtonView.Icon.VOL_HIGH);
        muteBtn.setActive(muted);
        volPctView.setText(String.format(Locale.ROOT, "%3d%%", Math.round(volume * 100f)));
        if (controller != null) controller.setVolume(volume);
    }

    private void renderPlayer() {
        if (controller == null) return;
        boolean hasItems = controller.getMediaItemCount() > 0;
        prevBtn.setEnabled(hasItems);
        playPauseBtn.setEnabled(hasItems);
        nextBtn.setEnabled(hasItems);
        stopBtn.setEnabled(hasItems);
        playPauseBtn.setIcon(hasItems && controller.isPlaying()
            ? IconButtonView.Icon.PAUSE : IconButtonView.Icon.PLAY_PAUSE);
        playPauseBtn.setActive(hasItems && !controller.isPlaying() && controller.getPlaybackState() != Player.STATE_IDLE);

        CharSequence title = controller.getMediaMetadata().title;
        nowView.setText(!hasItems || title == null ? tr().nowPlaceholder : title);

        MediaItem current = controller.getCurrentMediaItem();
        String curId = current != null ? current.mediaId : null;
        if (curId != null && !curId.equals(lastMediaId)) {
            lastMediaId = curId;
            clearAbLoop();
        } else if (curId == null) {
            lastMediaId = null;
        }

        if (current != null && hasItems) {
            Uri artUri = controller.getMediaMetadata().artworkUri;
            String thumb = artUri != null ? artUri.toString() : null;
            if (thumb == null) {
                try { thumb = Urls.thumbnail(Urls.videoId(current.mediaId)); } catch (Exception ignored) { }
            }
            if (thumb != null && Urls.isSafeHttpsUrl(thumb)) requestThumbnail(thumb);
            else clearThumbnail();
        } else {
            clearThumbnail();
        }

        uiHandler.removeCallbacks(progressTick);
        if (hasItems) {
            long pos = Math.max(0, controller.getCurrentPosition());
            long dur = Math.max(0, controller.getDuration());
            seekBar.setProgress(pos, dur);
            clockView.setText(fmtClock(pos) + " / " + fmtClock(dur));
            if (controller.isPlaying()) uiHandler.postDelayed(progressTick, 400);
        }

        if (controller.getPlayerError() != null) {
            setStatus(controller.getPlayWhenReady() ? StatusKind.ERROR_RETRY : StatusKind.ERROR_STOPPED, "");
        } else if (controller.isPlaying()) setStatus(StatusKind.PLAYING, "");
        else if (controller.getPlaybackState() == Player.STATE_BUFFERING) setStatus(StatusKind.BUFFERING, "");
        else if (hasItems) setStatus(StatusKind.PAUSED, "");
    }

    private void clearThumbnail() {
        thumbGeneration++;
        currentThumbUrl = null;
        if (thumbTask != null) { thumbTask.cancel(true); thumbTask = null; }
        if (thumbnailView != null) {
            thumbnailView.setImageDrawable(null);
            thumbnailView.setVisibility(View.GONE);
        }
    }

    private void requestThumbnail(final String thumbUrl) {
        if (thumbUrl.equals(currentThumbUrl)) return;
        if (thumbTask != null) thumbTask.cancel(true);
        currentThumbUrl = thumbUrl;
        final int token = ++thumbGeneration;
        thumbTask = thumbWorker.submit(() -> {
            Bitmap decoded = fetchThumbnailBitmap(thumbUrl);
            runOnUiThread(() -> {
                if (isDestroyed() || token != thumbGeneration || !thumbUrl.equals(currentThumbUrl)) {
                    if (decoded != null) decoded.recycle();
                    return;
                }
                if (decoded != null) {
                    thumbnailView.setImageBitmap(decoded);
                    thumbnailView.setVisibility(View.VISIBLE);
                } else {
                    thumbnailView.setImageDrawable(null);
                    thumbnailView.setVisibility(View.GONE);
                }
            });
        });
    }

    private static Bitmap fetchThumbnailBitmap(String thumbUrl) {
        Request req = new Request.Builder().url(thumbUrl).build();
        try (Response res = EcoApp.httpClient().newCall(req).execute()) {
            if (!res.isSuccessful() || res.body() == null) return null;
            try (InputStream in = res.body().byteStream()) {
                ByteArrayOutputStream out = new ByteArrayOutputStream(16 * 1024);
                byte[] buf = new byte[4096];
                int total = 0, n;
                while ((n = in.read(buf)) != -1) {
                    total += n;
                    if (total > MAX_THUMB_BYTES) return null;
                    out.write(buf, 0, n);
                }
                byte[] bytes = out.toByteArray();
                BitmapFactory.Options opts = new BitmapFactory.Options();
                opts.inPreferredConfig = Bitmap.Config.RGB_565;
                return BitmapFactory.decodeByteArray(bytes, 0, bytes.length, opts);
            }
        } catch (Exception ignored) {
            return null;
        }
    }

    private void refreshBookmarks() {
        List<String> names = new ArrayList<>();
        names.add(tr().selectBookmark);
        for (int i = 0; i < bookmarks.length(); i++) {
            JSONObject obj = bookmarks.optJSONObject(i);
            if (obj != null) names.add(obj.optString("title"));
        }
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this, android.R.layout.simple_spinner_item, names);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        savedView.setAdapter(adapter);
    }

    private void saveBookmark() {
        try {
            String canonical = SetExpr.parse(urlInput.getText().toString()).canonical();
            if (loadedUrl.isEmpty() || !loadedUrl.equals(canonical)) {
                setStatus(StatusKind.RAW, tr().errLoadFirst);
                return;
            }
            JSONArray fresh = new JSONArray();
            for (int i = 0; i < bookmarks.length(); i++) {
                if (!loadedUrl.equals(bookmarks.getJSONObject(i).getString("url"))) {
                    fresh.put(bookmarks.getJSONObject(i));
                }
            }
            if (fresh.length() >= 200) {
                setStatus(StatusKind.RAW, tr().errMaxBookmarks);
                return;
            }
            fresh.put(new JSONObject().put("title", loadedTitle).put("url", loadedUrl));
            bookmarks = fresh;
            persistBookmarks();
            setStatus(StatusKind.SAVED, "");
        } catch (Exception e) {
            setStatus(StatusKind.RAW, tr().errInvalidInput);
        }
    }

    private void removeBookmark() {
        int index = savedView.getSelectedItemPosition() - 1;
        if (index < 0) return;
        bookmarks.remove(index);
        persistBookmarks();
    }

    private void persistBookmarks() {
        prefs.edit().putString("playlists", bookmarks.toString()).apply();
        refreshBookmarks();
    }

    private static String fmtClock(long ms) {
        long s = Math.max(0, ms) / 1000;
        return (s / 60) + ":" + String.format(Locale.ROOT, "%02d", s % 60);
    }

    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }
    private LinearLayout row(LinearLayout root) { LinearLayout r = new LinearLayout(this); root.addView(r); return r; }

    private Button button(LinearLayout row, String title, Runnable action) {
        Button b = new Button(this);
        b.setText(title);
        b.setTextSize(12);
        b.setMinHeight(dp(34));
        b.setMinimumHeight(dp(34));
        b.setPadding(dp(4), dp(2), dp(4), dp(2));
        b.setOnClickListener(v -> action.run());
        row.addView(b, new LinearLayout.LayoutParams(0, -2, 1));
        return b;
    }

    private Button compactButton(LinearLayout row, String title, Runnable action) {
        Button b = new Button(this);
        b.setText(title);
        b.setTextSize(11);
        b.setMinWidth(dp(32));
        b.setMinimumWidth(dp(32));
        b.setMinHeight(dp(30));
        b.setMinimumHeight(dp(30));
        b.setPadding(dp(4), dp(2), dp(4), dp(2));
        b.setOnClickListener(v -> action.run());
        row.addView(b, new LinearLayout.LayoutParams(-2, -2));
        return b;
    }

    private IconButtonView iconBtn(LinearLayout row, IconButtonView.Icon icon, Runnable action) {
        IconButtonView b = new IconButtonView(this, icon);
        b.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, dp(36), 1);
        lp.setMargins(dp(2), 0, dp(2), 0);
        row.addView(b, lp);
        return b;
    }

    private TextView abChip(LinearLayout row, String text, int color, Runnable action) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(color);
        tv.setTextSize(11);
        tv.setTypeface(Typeface.MONOSPACE);
        tv.setBackgroundColor(0xFF1C2922);
        tv.setPadding(dp(6), dp(2), dp(6), dp(2));
        tv.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2);
        lp.leftMargin = dp(4);
        row.addView(tv, lp);
        return tv;
    }
}
