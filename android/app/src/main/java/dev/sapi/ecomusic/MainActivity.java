package dev.sapi.ecomusic;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.StateListDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.*;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.session.MediaController;
import androidx.media3.session.SessionCommand;
import androidx.media3.session.SessionResult;
import androidx.media3.session.SessionToken;
import com.google.common.util.concurrent.ListenableFuture;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class MainActivity extends Activity {
    private static final int REQ_OPEN_FILE = 101;
    private static final int REQ_OPEN_FOLDER = 102;

    // 4-state RepeatMode: 0=Off, 1=All, 2=One, 3=A-B Loop
    private static final int REP_OFF = 0;
    private static final int REP_ALL = 1;
    private static final int REP_ONE = 2;
    private static final int REP_AB = 3;

    // Retro-classic dark surface & WCAG AA contrast tokens
    private static final int COL_BG = 0xFF0E1512;
    private static final int COL_SURFACE = 0xFF16211C;
    private static final int COL_WELL_BG = 0xFF0A100D;
    private static final int COL_ROW_EVEN = 0xFF101815;
    private static final int COL_ROW_ODD = 0xFF15201B;
    private static final int COL_ROW_PLAYING = 0xFF173628;
    private static final int COL_HEADER_BG = 0xFF0A246A;
    private static final int COL_HEADER_LIGHT = 0xFF3E5EB5;
    private static final int COL_HEADER_DARK = 0xFF041136;
    private static final int COL_BTN_BG = 0xFF1F2C26;
    private static final int COL_BTN_PRESSED = 0xFF15201B;
    private static final int COL_BTN_DISABLED = 0xFF141C18;
    private static final int COL_BEVEL_LIGHT = 0xFF476054;
    private static final int COL_BEVEL_DARK = 0xFF070B09;
    private static final int COL_TEXT_PRIMARY = 0xFFEAF7EE;
    private static final int COL_TEXT_MUTED = 0xFF9EB8AA;
    private static final int COL_TEXT_HINT = 0xFF8AA396;
    private static final int COL_TEXT_DISABLED = 0xFF607369;
    private static final int COL_ACCENT = 0xFF4EE068;
    private static final int COL_ERROR = 0xFFFF6B6B;
    private static final int COL_LCD_BG = 0xFF141B16;

    private enum StatusKind {
        READY, LOADING, LOADING_MORE, FETCHING_AUDIO, PLAYING, BUFFERING, PAUSED,
        STOPPED, ERROR_RETRY, ERROR_STOPPED, LOADED, SAVED, REMOVED, RAW
    }

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private ListenableFuture<MediaController> future;
    private MediaController controller;

    private BookmarkStore store;
    private ThumbnailLoader thumbnailLoader;

    private I18n.Lang lang = I18n.Lang.JA;
    private TextView headerCountView, statusView, nowView, clockView, volPctView, searchMetaView, emptyListView;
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
    private TrackListAdapter listAdapter;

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
    private long abStartMs = -1L;
    private long abEndMs = -1L;
    private String lastMediaId = null;
    private boolean isCurrentlyPlaying = false;

    private boolean searchCaseSensitive = false;
    private String searchError = null;
    private boolean suppressUrlWatcher = false;
    private boolean suppressLangSelect = false;
    private boolean suppressBookmarkSelect = false;

    private String loadedUrl = "", loadedTitle = "";
    private StatusKind statusKind = StatusKind.READY;
    private String statusRaw = "";

    private final Runnable progressTick = new Runnable() {
        @Override public void run() {
            if (controller != null && controller.getMediaItemCount() > 0) {
                long pos = Math.max(0L, controller.getCurrentPosition());
                long dur = Math.max(0L, controller.getDuration());
                seekBar.setProgress(pos, dur);
                clockView.setText(fmtClock(seekBar.getDisplayPositionMs()) + " / " + fmtClock(dur));
                if (controller.isPlaying()) {
                    uiHandler.postDelayed(this, 250L);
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
        store = new BookmarkStore(this);
        lang = store.loadLanguage();
        shuffleOn = store.loadShuffle();
        repeatMode = store.loadRepeatMode(REP_OFF, REP_ALL);
        volume = store.loadVolume();
        preMuteVolume = volume > 0.01f ? volume : 0.70f;

        LinearLayout root = buildLayout();
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) {
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                var bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime());
                v.setPadding(dp(12) + bars.left, dp(10) + bars.top, dp(12) + bars.right, dp(10) + bars.bottom);
                return insets;
            });
        }
        thumbnailLoader = new ThumbnailLoader(thumbnailView, uiHandler);

        applyLanguage();
        updateActionButtonsEnabled();
        acceptShare(getIntent());
        if (Build.VERSION.SDK_INT >= 33
            && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 1);
        }
    }

    private LinearLayout buildLayout() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(COL_BG);
        root.setPadding(dp(12), dp(10), dp(12), dp(10));

        buildHeaderRow(root);
        buildSourceControls(root);
        buildSearchRow(root);
        buildTrackList(root);
        buildTransportRow(root);
        buildVolumeRow(root);
        buildNowPlayingCard(root);
        buildStatusBar(root);
        return root;
    }

    private void buildHeaderRow(LinearLayout root) {
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setBackground(bevelBox(COL_HEADER_BG, COL_HEADER_LIGHT, COL_HEADER_DARK));
        header.setPadding(dp(10), dp(6), dp(6), dp(6));
        LinearLayout.LayoutParams headerLp = new LinearLayout.LayoutParams(-1, -2);
        headerLp.bottomMargin = dp(8);
        root.addView(header, headerLp);

        TextView titleView = new TextView(this);
        titleView.setText("Eco Music");
        titleView.setTextColor(0xFFFFFFFF);
        titleView.setTextSize(17);
        titleView.setTypeface(Typeface.DEFAULT_BOLD);
        header.addView(titleView);

        headerCountView = new TextView(this);
        headerCountView.setTextColor(0xFFE0ECFF);
        headerCountView.setTextSize(12);
        headerCountView.setTypeface(Typeface.MONOSPACE);
        headerCountView.setGravity(Gravity.END);
        headerCountView.setPadding(dp(8), 0, dp(8), 0);
        header.addView(headerCountView, new LinearLayout.LayoutParams(0, -2, 1));

        langSpinner = new Spinner(this);
        langSpinner.setMinimumHeight(dp(44));
        langSpinner.setPopupBackgroundDrawable(new ColorDrawable(COL_SURFACE));
        I18n.Lang[] allLangs = I18n.Lang.values();
        String[] langNames = new String[allLangs.length];
        for (int i = 0; i < allLangs.length; i++) langNames[i] = allLangs[i].shortCode;
        langSpinner.setAdapter(styledSpinnerAdapter(langNames, true));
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
                    store.saveLanguage(lang);
                    applyLanguage();
                }
            }
        });
        header.addView(langSpinner);
    }

    private void buildSourceControls(LinearLayout root) {
        savedView = new Spinner(this);
        savedView.setMinimumHeight(dp(48));
        savedView.setBackground(bevelBox(COL_BTN_BG, COL_BEVEL_LIGHT, COL_BEVEL_DARK));
        savedView.setPopupBackgroundDrawable(new ColorDrawable(COL_SURFACE));
        savedView.setPadding(dp(10), dp(4), dp(10), dp(4));
        LinearLayout.LayoutParams savedLp = new LinearLayout.LayoutParams(-1, dp(48));
        savedLp.bottomMargin = dp(6);
        root.addView(savedView, savedLp);
        savedView.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override public void onNothingSelected(AdapterView<?> p) { updateActionButtonsEnabled(); }
            @Override public void onItemSelected(AdapterView<?> p, View v, int pos, long id) {
                updateActionButtonsEnabled();
                if (suppressBookmarkSelect) return;
                if (pos > 0) {
                    String url = store.urlAt(pos - 1);
                    if (url != null) {
                        setUrlQuietly(url);
                        loadWithAutoplay(false);
                    }
                }
            }
        });

        urlInput = new EditText(this);
        urlInput.setSingleLine(true);
        urlInput.setTextSize(13);
        urlInput.setTextColor(COL_TEXT_PRIMARY);
        urlInput.setHintTextColor(COL_TEXT_HINT);
        urlInput.setBackground(bevelInputBg());
        urlInput.setPadding(dp(10), dp(8), dp(10), dp(8));
        urlInput.setMinimumHeight(dp(48));
        setUrlQuietly(store.loadLastUrl());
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
        LinearLayout.LayoutParams urlLp = new LinearLayout.LayoutParams(-1, dp(48));
        urlLp.bottomMargin = dp(6);
        root.addView(urlInput, urlLp);

        LinearLayout actions = row(root);
        LinearLayout.LayoutParams actLp = (LinearLayout.LayoutParams) actions.getLayoutParams();
        actLp.bottomMargin = dp(8);
        loadButton = button(actions, "", () -> loadWithAutoplay(false), true);
        localButton = button(actions, "", this::openLocalPicker, false);
        saveButton = button(actions, "", this::saveBookmark, false);
        removeButton = button(actions, "", this::removeBookmark, false);
    }

    private void buildSearchRow(LinearLayout root) {
        LinearLayout searchRow = row(root);
        searchRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams srLp = (LinearLayout.LayoutParams) searchRow.getLayoutParams();
        srLp.bottomMargin = dp(6);

        searchInput = new EditText(this);
        searchInput.setSingleLine(true);
        searchInput.setTextSize(13);
        searchInput.setTextColor(COL_TEXT_PRIMARY);
        searchInput.setHintTextColor(COL_TEXT_HINT);
        searchInput.setBackground(bevelInputBg());
        searchInput.setPadding(dp(10), dp(6), dp(10), dp(6));
        searchInput.setMinimumHeight(dp(44));
        searchInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) { }
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) { }
            @Override public void afterTextChanged(Editable s) { rebuildFilter(); }
        });
        searchRow.addView(searchInput, new LinearLayout.LayoutParams(0, dp(44), 1));

        caseButton = compactButton(searchRow, "Aa", () -> {
            searchCaseSensitive = !searchCaseSensitive;
            caseButton.setSelected(searchCaseSensitive);
            caseButton.setTextColor(searchCaseSensitive ? COL_ACCENT : COL_TEXT_PRIMARY);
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
        searchMetaView.setTextColor(COL_TEXT_MUTED);
        searchMetaView.setGravity(Gravity.CENTER);
        searchMetaView.setBackground(bevelBox(COL_WELL_BG, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        searchMetaView.setPadding(dp(8), dp(4), dp(8), dp(4));
        searchMetaView.setText("PCRE");
        LinearLayout.LayoutParams metaLp = new LinearLayout.LayoutParams(-2, dp(44));
        metaLp.leftMargin = dp(6);
        searchRow.addView(searchMetaView, metaLp);
    }

    private void buildTrackList(LinearLayout root) {
        FrameLayout listContainer = new FrameLayout(this);
        listContainer.setBackground(bevelBox(COL_WELL_BG, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        listContainer.setPadding(dp(2), dp(2), dp(2), dp(2));
        LinearLayout.LayoutParams containerLp = new LinearLayout.LayoutParams(-1, 0, 1);
        containerLp.bottomMargin = dp(8);
        root.addView(listContainer, containerLp);

        list = new ListView(this);
        list.setChoiceMode(ListView.CHOICE_MODE_SINGLE);
        list.setDivider(new ColorDrawable(0xFF1B2721));
        list.setDividerHeight(Math.max(1, dp(1)));
        listAdapter = new TrackListAdapter();
        list.setAdapter(listAdapter);
        listContainer.addView(list, new FrameLayout.LayoutParams(-1, -1));

        emptyListView = new TextView(this);
        emptyListView.setGravity(Gravity.CENTER);
        emptyListView.setTextColor(COL_TEXT_MUTED);
        emptyListView.setTextSize(14);
        emptyListView.setPadding(dp(24), dp(24), dp(24), dp(24));
        listContainer.addView(emptyListView, new FrameLayout.LayoutParams(-1, -1));
        list.setEmptyView(emptyListView);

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
    }

    private void buildTransportRow(LinearLayout root) {
        LinearLayout transport = row(root);
        LinearLayout.LayoutParams trLp = (LinearLayout.LayoutParams) transport.getLayoutParams();
        trLp.bottomMargin = dp(6);

        playBtn = iconBtn(transport, IconButtonView.Icon.PLAY, () -> play(-1));
        playBtn.setEnabled(false);
        prevBtn = iconBtn(transport, IconButtonView.Icon.PREV, () -> { if (controller != null) controller.seekToPreviousMediaItem(); });
        playPauseBtn = iconBtn(transport, IconButtonView.Icon.PLAY_PAUSE, this::togglePlayPause);
        nextBtn = iconBtn(transport, IconButtonView.Icon.NEXT, () -> { if (controller != null) controller.seekToNextMediaItem(); });
        stopBtn = iconBtn(transport, IconButtonView.Icon.STOP, this::stopPlayback);
        shuffleBtn = iconBtn(transport, IconButtonView.Icon.SHUFFLE, () -> {
            shuffleOn = !shuffleOn;
            store.saveShuffle(shuffleOn);
            shuffleBtn.setActive(shuffleOn);
            updateToggleDescriptions();
        });
        shuffleBtn.setActive(shuffleOn);
        repeatBtn = iconBtn(transport, IconButtonView.Icon.REPEAT, this::cycleRepeatMode);
        updateRepeatButtonUi();
    }

    private void buildVolumeRow(LinearLayout root) {
        LinearLayout volRow = row(root);
        volRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams vrLp = (LinearLayout.LayoutParams) volRow.getLayoutParams();
        vrLp.bottomMargin = dp(8);

        muteBtn = new IconButtonView(this, volume <= 0.001f ? IconButtonView.Icon.VOL_MUTE : IconButtonView.Icon.VOL_HIGH);
        muteBtn.setOnClickListener(v -> toggleMute());
        LinearLayout.LayoutParams muteLp = new LinearLayout.LayoutParams(dp(48), dp(48));
        muteLp.rightMargin = dp(6);
        volRow.addView(muteBtn, muteLp);

        volumeBar = new SeekBar(this);
        volumeBar.setMax(100);
        volumeBar.setMinimumHeight(dp(44));
        volumeBar.setProgress(Math.round(volume * 100f));
        volumeBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int progress, boolean fromUser) {
                if (!fromUser) return;
                volume = progress / 100f;
                if (volume > 0.01f) preMuteVolume = volume;
                applyVolumeUiAndPlayer();
                store.saveVolume(volume);
            }
            @Override public void onStartTrackingTouch(SeekBar sb) { }
            @Override public void onStopTrackingTouch(SeekBar sb) { }
        });
        volRow.addView(volumeBar, new LinearLayout.LayoutParams(0, dp(44), 1));

        volPctView = new TextView(this);
        volPctView.setTypeface(Typeface.MONOSPACE);
        volPctView.setTextSize(12);
        volPctView.setTextColor(COL_TEXT_MUTED);
        volPctView.setPadding(dp(6), 0, dp(2), 0);
        volRow.addView(volPctView);
        applyVolumeUiAndPlayer();
    }

    private void buildNowPlayingCard(LinearLayout root) {
        LinearLayout lcdCard = new LinearLayout(this);
        lcdCard.setOrientation(LinearLayout.HORIZONTAL);
        lcdCard.setGravity(Gravity.CENTER_VERTICAL);
        lcdCard.setBackground(bevelBox(COL_LCD_BG, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        lcdCard.setPadding(dp(8), dp(8), dp(8), dp(6));
        LinearLayout.LayoutParams lcdLp = new LinearLayout.LayoutParams(-1, -2);
        lcdLp.bottomMargin = dp(6);
        root.addView(lcdCard, lcdLp);

        thumbnailView = new ImageView(this);
        thumbnailView.setScaleType(ImageView.ScaleType.CENTER_CROP);
        thumbnailView.setVisibility(View.GONE);
        thumbnailView.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams thumbParams = new LinearLayout.LayoutParams(dp(96), dp(54));
        thumbParams.setMargins(0, 0, dp(10), 0);
        lcdCard.addView(thumbnailView, thumbParams);

        LinearLayout lcdCol = new LinearLayout(this);
        lcdCol.setOrientation(LinearLayout.VERTICAL);
        lcdCard.addView(lcdCol, new LinearLayout.LayoutParams(0, -2, 1));

        nowView = new TextView(this);
        nowView.setTextColor(COL_TEXT_PRIMARY);
        nowView.setTextSize(14);
        nowView.setTypeface(Typeface.DEFAULT_BOLD);
        nowView.setSingleLine(true);
        nowView.setEllipsize(TextUtils.TruncateAt.END);
        lcdCol.addView(nowView);

        LinearLayout clockRow = new LinearLayout(this);
        clockRow.setOrientation(LinearLayout.HORIZONTAL);
        clockRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams crLp = new LinearLayout.LayoutParams(-1, -2);
        crLp.topMargin = dp(4);
        lcdCol.addView(clockRow, crLp);

        clockView = new TextView(this);
        clockView.setText("0:00 / 0:00");
        clockView.setTextColor(COL_ACCENT);
        clockView.setTextSize(12);
        clockView.setTypeface(Typeface.MONOSPACE);
        clockRow.addView(clockView, new LinearLayout.LayoutParams(0, -2, 1));

        chipA = abChip(clockRow, "A", AbSeekBarView.COL_AB_START, () -> setAbPointAtCurrent(true));
        chipB = abChip(clockRow, "B", AbSeekBarView.COL_AB_END, () -> setAbPointAtCurrent(false));
        chipClearAb = abChip(clockRow, "×", COL_TEXT_PRIMARY, this::clearAbLoop);
        chipClearAb.setVisibility(View.GONE);
        chipA.setEnabled(false);
        chipB.setEnabled(false);
        chipA.setAlpha(0.45f);
        chipB.setAlpha(0.45f);

        seekBar = new AbSeekBarView(this);
        seekBar.setListener(new AbSeekBarView.Listener() {
            @Override public void onSeek(long targetMs) {
                if (controller != null) controller.seekTo(targetMs);
            }
            @Override public void onAbChanged(long startMs, long endMs, boolean committed) {
                abStartMs = startMs;
                abEndMs = endMs;
                onAbRangeUpdated(committed);
            }
        });
        LinearLayout.LayoutParams sbParams = new LinearLayout.LayoutParams(-1, dp(44));
        sbParams.topMargin = dp(2);
        lcdCol.addView(seekBar, sbParams);
    }

    private void buildStatusBar(LinearLayout root) {
        statusView = new TextView(this);
        statusView.setTextSize(12);
        statusView.setTextColor(COL_TEXT_MUTED);
        statusView.setSingleLine(true);
        statusView.setEllipsize(TextUtils.TruncateAt.END);
        statusView.setBackground(bevelBox(COL_SURFACE, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        statusView.setPadding(dp(8), dp(5), dp(8), dp(5));
        root.addView(statusView, new LinearLayout.LayoutParams(-1, -2));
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
                restoreAbLoopFromService();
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
        thumbnailLoader.clear();
        super.onStop();
    }

    @Override protected void onDestroy() {
        uiHandler.removeCallbacksAndMessages(null);
        if (thumbnailLoader != null) thumbnailLoader.release();
        worker.shutdownNow();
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

        // Accessible labels (TalkBack / Switch Access) for all non-text controls
        langSpinner.setContentDescription(s.cdLanguage);
        playBtn.setContentDescription(s.cdPlay);
        prevBtn.setContentDescription(s.cdPrev);
        playPauseBtn.setContentDescription(s.cdPlayPause);
        nextBtn.setContentDescription(s.cdNext);
        stopBtn.setContentDescription(s.cdStop);
        muteBtn.setContentDescription(s.cdMute);
        volumeBar.setContentDescription(s.cdVolume);
        seekBar.setContentDescription(s.cdSeek);
        caseButton.setContentDescription(s.cdCaseSensitive);
        clearSearchButton.setContentDescription(s.cdClearSearch);
        chipA.setContentDescription(s.cdSetA);
        chipB.setContentDescription(s.cdSetB);
        chipClearAb.setContentDescription(s.cdClearAb);
        updateToggleDescriptions();

        refreshBookmarks();
        updateHeaderCount();
        updateEmptyStateText();
        renderStatusText();
        if (controller == null || controller.getMediaItemCount() == 0) {
            nowView.setText(s.nowPlaceholder);
        }
    }

    private void updateToggleDescriptions() {
        I18n.Strings s = tr();
        if (shuffleBtn != null) {
            shuffleBtn.setContentDescription(shuffleOn ? s.cdShuffleOn : s.cdShuffleOff);
        }
        if (repeatBtn != null) {
            switch (repeatMode) {
                case REP_ALL: repeatBtn.setContentDescription(s.cdRepeatAll); break;
                case REP_ONE: repeatBtn.setContentDescription(s.cdRepeatOne); break;
                case REP_AB: repeatBtn.setContentDescription(s.cdRepeatAb); break;
                default: repeatBtn.setContentDescription(s.cdRepeatOff); break;
            }
        }
    }

    private void updateEmptyStateText() {
        if (emptyListView == null) return;
        I18n.Strings s = tr();
        if (busy) {
            emptyListView.setText(s.statusLoading);
        } else if (isSearchActive() && searchError == null) {
            emptyListView.setText(s.emptySearchHint);
        } else if (searchError != null) {
            emptyListView.setText(searchError);
        } else {
            emptyListView.setText(s.emptyTracksHint);
        }
    }

    private void updateActionButtonsEnabled() {
        if (loadButton != null) loadButton.setEnabled(!busy);
        if (localButton != null) localButton.setEnabled(!busy);
        if (saveButton != null) saveButton.setEnabled(!busy && !loadedUrl.isEmpty());
        if (removeButton != null) {
            removeButton.setEnabled(!busy && savedView != null && savedView.getSelectedItemPosition() > 0);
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
            case REMOVED: statusView.setText(s.statusRemoved); break;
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
        } catch (Exception firstErr) {
            String extracted = Urls.extractFirstUrl(raw);
            if (extracted != null) {
                try {
                    expr = SetExpr.parse(extracted);
                    raw = extracted;
                    setUrlQuietly(extracted);
                } catch (Exception secondErr) {
                    setStatus(StatusKind.RAW, tr().errInvalidInput);
                    return;
                }
            } else {
                setStatus(StatusKind.RAW, tr().errInvalidInput);
                return;
            }
        }
        final String loadInput = raw;
        autoplayAfterLoad = autoplay || expr.isSingleTrack();
        busy = true;
        loadingMore = false;
        stickToBottomOnAppend = false;
        nextCursor = null;
        totalHint = -1;
        updateActionButtonsEnabled();
        updateEmptyStateText();
        setStatus(StatusKind.LOADING, "");
        final int token = ++loadGeneration;
        store.saveLastUrl(expr.canonical());

        worker.submit(() -> {
            try {
                Extractor.LoadedSource result = Extractor.loadSource(getApplicationContext(), loadInput);
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    tracks.clear();
                    tracks.addAll(result.tracks);
                    loadedUrl = result.canonicalUrl;
                    loadedTitle = result.title;
                    nextCursor = result.nextCursor;
                    totalHint = result.totalHint;
                    busy = false;
                    int selPos = savedView.getSelectedItemPosition();
                    String selUrl = selPos > 0 ? store.urlAt(selPos - 1) : null;
                    if (selUrl == null || !selUrl.equals(loadedUrl)) {
                        suppressBookmarkSelect = true;
                        savedView.setSelection(0);
                        suppressBookmarkSelect = false;
                    }
                    updateActionButtonsEnabled();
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
                Log.w("EcoMusic", "loadSource failed for " + loadInput, e);
                runOnUiThread(() -> {
                    if (isDestroyed() || token != loadGeneration) return;
                    busy = false;
                    autoplayAfterLoad = false;
                    updateActionButtonsEnabled();
                    updateEmptyStateText();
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
        String q = searchInput == null ? "" : searchInput.getText().toString().trim();
        TrackFilter.Result res = TrackFilter.apply(tracks, q, searchCaseSensitive);
        filteredIndices.clear();
        filteredIndices.addAll(res.indices);
        displayTitles.clear();
        displayTitles.addAll(res.titles);
        searchError = res.error;
        clearSearchButton.setVisibility(q.isEmpty() ? View.GONE : View.VISIBLE);

        if (q.isEmpty()) {
            searchMetaView.setText("PCRE");
            searchMetaView.setTextColor(COL_TEXT_MUTED);
            moreSearchButton.setVisibility(View.GONE);
        } else if (res.hasError()) {
            searchMetaView.setText("ERR");
            searchMetaView.setTextColor(COL_ERROR);
            moreSearchButton.setVisibility(View.GONE);
        } else {
            searchMetaView.setText(filteredIndices.size() + "/" + tracks.size());
            searchMetaView.setTextColor(COL_TEXT_MUTED);
            moreSearchButton.setVisibility(nextCursor != null && !loadingMore ? View.VISIBLE : View.GONE);
        }
        updateEmptyStateText();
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
        thumbnailLoader.clear();
        lastMediaId = null;
        isCurrentlyPlaying = false;
        listAdapter.notifyDataSetChanged();
        seekBar.setProgress(0, 0);
        clockView.setText("0:00 / 0:00");
        nowView.setText(tr().nowPlaceholder);
        setStatus(StatusKind.STOPPED, "");
    }

    private void cycleRepeatMode() {
        repeatMode = (repeatMode + 1) % 4;
        store.saveRepeatMode(repeatMode);
        if (repeatMode == REP_AB && controller != null && controller.getDuration() > 500L) {
            long dur = controller.getDuration();
            if (abStartMs < 0L && abEndMs < 0L) {
                abStartMs = 0L;
                abEndMs = dur;
            } else if (abStartMs >= 0L && abEndMs < 0L) {
                abEndMs = dur;
            } else if (abStartMs < 0L && abEndMs > 200L) {
                abStartMs = 0L;
            }
            renderAbUi();
        }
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
        updateToggleDescriptions();
    }

    private void applyPlayerRepeatMode() {
        if (controller == null) return;
        if (repeatMode == REP_ALL) controller.setRepeatMode(Player.REPEAT_MODE_ALL);
        else if (repeatMode == REP_ONE) controller.setRepeatMode(Player.REPEAT_MODE_ONE);
        else controller.setRepeatMode(Player.REPEAT_MODE_OFF);
    }

    private void setAbPointAtCurrent(boolean isStart) {
        if (controller == null || controller.getDuration() <= 500L) return;
        long dur = controller.getDuration();
        long pos = Math.max(0L, Math.min(dur, controller.getCurrentPosition()));
        if (isStart) {
            if (abEndMs >= 0L && pos >= abEndMs) {
                abStartMs = abEndMs;
                abEndMs = Math.min(dur, Math.max(pos, abEndMs + 500L));
            } else {
                abStartMs = pos;
            }
        } else {
            if (abStartMs < 0L && pos > 200L) {
                abStartMs = 0L;
                abEndMs = pos;
            } else if (abStartMs >= 0L && pos <= abStartMs) {
                abEndMs = Math.min(dur, Math.max(abStartMs, pos + 500L));
                abStartMs = Math.max(0L, Math.min(pos, abStartMs - 500L));
            } else {
                abEndMs = pos;
            }
        }
        onAbRangeUpdated(true);
    }

    private void renderAbUi() {
        seekBar.setAbRange(abStartMs, abEndMs);
        chipA.setText(abStartMs >= 0L ? ("A " + fmtClock(abStartMs)) : "A");
        chipB.setText(abEndMs >= 0L ? ("B " + fmtClock(abEndMs)) : "B");
        chipA.setBackground(abChipBg(AbSeekBarView.COL_AB_START, abStartMs >= 0L));
        chipB.setBackground(abChipBg(AbSeekBarView.COL_AB_END, abEndMs >= 0L));
        chipClearAb.setVisibility((abStartMs >= 0L || abEndMs >= 0L) ? View.VISIBLE : View.GONE);
    }

    private void onAbRangeUpdated(boolean commitToService) {
        renderAbUi();
        if (abStartMs >= 0L && abEndMs > abStartMs + 200L && repeatMode != REP_AB) {
            repeatMode = REP_AB;
            store.saveRepeatMode(repeatMode);
            updateRepeatButtonUi();
            applyPlayerRepeatMode();
        }
        if (commitToService) {
            syncAbLoopToService();
        }
    }

    private void clearAbLoop() {
        abStartMs = -1L;
        abEndMs = -1L;
        renderAbUi();
        syncAbLoopToService();
    }

    private void syncAbLoopToService() {
        if (controller == null) return;
        Bundle args = new Bundle();
        if (repeatMode == REP_AB && abStartMs >= 0L && abEndMs > abStartMs + 200L) {
            args.putLong(PlaybackService.EXTRA_AB_START_MS, abStartMs);
            args.putLong(PlaybackService.EXTRA_AB_END_MS, abEndMs);
        } else {
            args.putLong(PlaybackService.EXTRA_AB_START_MS, -1L);
            args.putLong(PlaybackService.EXTRA_AB_END_MS, -1L);
        }
        controller.sendCustomCommand(new SessionCommand(PlaybackService.ACTION_SET_AB_LOOP, Bundle.EMPTY), args);
    }

    private void restoreAbLoopFromService() {
        if (controller == null) return;
        ListenableFuture<SessionResult> req = controller.sendCustomCommand(
            new SessionCommand(PlaybackService.ACTION_GET_AB_LOOP, Bundle.EMPTY), Bundle.EMPTY);
        req.addListener(() -> {
            if (isDestroyed()) return;
            try {
                SessionResult res = req.get();
                if (res != null && res.extras != null) {
                    long a = res.extras.getLong(PlaybackService.EXTRA_AB_START_MS, -1L);
                    long b = res.extras.getLong(PlaybackService.EXTRA_AB_END_MS, -1L);
                    if (a >= 0L && b > a + 200L) {
                        abStartMs = a;
                        abEndMs = b;
                        repeatMode = REP_AB;
                        updateRepeatButtonUi();
                        renderAbUi();
                    }
                }
            } catch (Exception ignored) { }
        }, this::runOnUiThread);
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
        store.saveVolume(volume);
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
        long dur = hasItems ? Math.max(0L, controller.getDuration()) : 0L;
        prevBtn.setEnabled(hasItems);
        playPauseBtn.setEnabled(hasItems);
        nextBtn.setEnabled(hasItems);
        stopBtn.setEnabled(hasItems);
        chipA.setEnabled(hasItems && dur > 500L);
        chipB.setEnabled(hasItems && dur > 500L);
        chipA.setAlpha(chipA.isEnabled() ? 1.0f : 0.45f);
        chipB.setAlpha(chipB.isEnabled() ? 1.0f : 0.45f);

        boolean playingNow = hasItems && controller.isPlaying();
        playPauseBtn.setIcon(playingNow
            ? IconButtonView.Icon.PAUSE : IconButtonView.Icon.PLAY_PAUSE);
        playPauseBtn.setActive(hasItems && !playingNow && controller.getPlaybackState() != Player.STATE_IDLE);

        CharSequence title = controller.getMediaMetadata().title;
        nowView.setText(!hasItems || title == null ? tr().nowPlaceholder : title);

        MediaItem current = controller.getCurrentMediaItem();
        String curId = current != null ? current.mediaId : null;
        boolean playingChanged = !TextUtils.equals(lastMediaId, curId) || isCurrentlyPlaying != playingNow;
        if (curId != null) {
            if (lastMediaId != null && !curId.equals(lastMediaId)) {
                clearAbLoop();
            }
            lastMediaId = curId;
        } else {
            lastMediaId = null;
        }
        isCurrentlyPlaying = playingNow;
        if (playingChanged && listAdapter != null) {
            listAdapter.notifyDataSetChanged();
        }

        if (current != null && hasItems) {
            Uri artUri = controller.getMediaMetadata().artworkUri;
            String thumb = artUri != null ? artUri.toString() : null;
            if (thumb == null) {
                try { thumb = Urls.thumbnail(Urls.videoId(current.mediaId)); } catch (Exception ignored) { }
            }
            thumbnailLoader.load(thumb);
        } else {
            thumbnailLoader.clear();
        }

        uiHandler.removeCallbacks(progressTick);
        if (hasItems) {
            long pos = Math.max(0L, controller.getCurrentPosition());
            seekBar.setProgress(pos, dur);
            clockView.setText(fmtClock(pos) + " / " + fmtClock(dur));
            if (playingNow) uiHandler.postDelayed(progressTick, 250L);
        }

        if (controller.getPlayerError() != null) {
            setStatus(controller.getPlayWhenReady() ? StatusKind.ERROR_RETRY : StatusKind.ERROR_STOPPED, "");
        } else if (playingNow) setStatus(StatusKind.PLAYING, "");
        else if (controller.getPlaybackState() == Player.STATE_BUFFERING) setStatus(StatusKind.BUFFERING, "");
        else if (hasItems) setStatus(StatusKind.PAUSED, "");
    }

    private void refreshBookmarks() {
        List<String> names = store.bookmarkTitles(tr().selectBookmark);
        savedView.setAdapter(styledSpinnerAdapter(names.toArray(new String[0]), false));
        updateActionButtonsEnabled();
    }

    private void saveBookmark() {
        try {
            String canonical = SetExpr.parse(urlInput.getText().toString()).canonical();
            if (loadedUrl.isEmpty() || !loadedUrl.equals(canonical)) {
                setStatus(StatusKind.RAW, tr().errLoadFirst);
                return;
            }
            if (!store.saveBookmark(loadedTitle, loadedUrl)) {
                setStatus(StatusKind.RAW, tr().errMaxBookmarks);
                return;
            }
            refreshBookmarks();
            setStatus(StatusKind.SAVED, "");
        } catch (Exception e) {
            setStatus(StatusKind.RAW, tr().errInvalidInput);
        }
    }

    private void removeBookmark() {
        int index = savedView.getSelectedItemPosition() - 1;
        if (store.removeBookmark(index)) {
            refreshBookmarks();
            setStatus(StatusKind.REMOVED, "");
        }
    }

    private static String fmtClock(long ms) {
        long s = Math.max(0L, ms) / 1000L;
        return (s / 60L) + ":" + String.format(Locale.ROOT, "%02d", s % 60L);
    }

    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }

    private LinearLayout row(LinearLayout root) {
        LinearLayout r = new LinearLayout(this);
        r.setOrientation(LinearLayout.HORIZONTAL);
        root.addView(r, new LinearLayout.LayoutParams(-1, -2));
        return r;
    }

    private ArrayAdapter<String> styledSpinnerAdapter(String[] items, boolean compact) {
        return new ArrayAdapter<>(this, android.R.layout.simple_spinner_item, items) {
            @Override public View getView(int position, View convertView, ViewGroup parent) {
                TextView tv = (TextView) super.getView(position, convertView, parent);
                tv.setTextColor(compact ? 0xFFFFFFFF : COL_TEXT_PRIMARY);
                tv.setTextSize(compact ? 12 : 13);
                tv.setSingleLine(true);
                tv.setEllipsize(TextUtils.TruncateAt.END);
                tv.setPadding(dp(4), dp(4), dp(4), dp(4));
                return tv;
            }
            @Override public View getDropDownView(int position, View convertView, ViewGroup parent) {
                TextView tv = (TextView) super.getDropDownView(position, convertView, parent);
                tv.setBackgroundColor(COL_SURFACE);
                tv.setTextColor(COL_TEXT_PRIMARY);
                tv.setTextSize(14);
                tv.setMinimumHeight(dp(48));
                tv.setGravity(Gravity.CENTER_VERTICAL);
                tv.setPadding(dp(12), dp(8), dp(12), dp(8));
                return tv;
            }
        };
    }

    private Drawable bevelBox(int fill, int topLeft, int bottomRight) {
        int b = Math.max(1, dp(1));
        GradientDrawable outer = new GradientDrawable();
        outer.setColor(bottomRight);
        GradientDrawable tl = new GradientDrawable();
        tl.setColor(topLeft);
        GradientDrawable inner = new GradientDrawable();
        inner.setColor(fill);
        LayerDrawable ld = new LayerDrawable(new Drawable[]{outer, tl, inner});
        ld.setLayerInset(1, 0, 0, b, b);
        ld.setLayerInset(2, b, b, b, b);
        return ld;
    }

    private Drawable bevelButtonBg() {
        StateListDrawable states = new StateListDrawable();
        states.addState(new int[]{-android.R.attr.state_enabled},
            bevelBox(COL_BTN_DISABLED, 0xFF28362F, COL_BEVEL_DARK));
        states.addState(new int[]{android.R.attr.state_pressed},
            bevelBox(COL_BTN_PRESSED, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        states.addState(new int[]{android.R.attr.state_selected},
            bevelBox(COL_ROW_PLAYING, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        states.addState(new int[]{android.R.attr.state_focused},
            bevelBox(COL_BTN_BG, COL_ACCENT, COL_ACCENT));
        states.addState(new int[]{},
            bevelBox(COL_BTN_BG, COL_BEVEL_LIGHT, COL_BEVEL_DARK));
        return states;
    }

    private Drawable bevelInputBg() {
        StateListDrawable states = new StateListDrawable();
        states.addState(new int[]{android.R.attr.state_focused},
            bevelBox(COL_WELL_BG, COL_ACCENT, COL_ACCENT));
        states.addState(new int[]{},
            bevelBox(COL_WELL_BG, COL_BEVEL_DARK, COL_BEVEL_LIGHT));
        return states;
    }

    private Drawable abChipBg(int borderColor, boolean active) {
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(active ? 0xFF22362B : 0xFF17231C);
        bg.setStroke(Math.max(1, dp(1)), borderColor);
        return bg;
    }

    private ColorStateList buttonTextColors() {
        return new ColorStateList(
            new int[][]{new int[]{-android.R.attr.state_enabled}, new int[]{}},
            new int[]{COL_TEXT_DISABLED, COL_TEXT_PRIMARY}
        );
    }

    private Button button(LinearLayout row, String title, Runnable action, boolean first) {
        Button b = new Button(this);
        b.setText(title);
        b.setAllCaps(false);
        b.setTextSize(13);
        b.setTextColor(buttonTextColors());
        b.setBackground(bevelButtonBg());
        b.setMinHeight(dp(44));
        b.setMinimumHeight(dp(44));
        b.setPadding(dp(6), dp(4), dp(6), dp(4));
        b.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, dp(44), 1);
        if (!first) lp.leftMargin = dp(6);
        row.addView(b, lp);
        return b;
    }

    private Button compactButton(LinearLayout row, String title, Runnable action) {
        Button b = new Button(this);
        b.setText(title);
        b.setAllCaps(false);
        b.setTextSize(12);
        b.setTypeface(Typeface.MONOSPACE);
        b.setTextColor(buttonTextColors());
        b.setBackground(bevelButtonBg());
        b.setMinWidth(dp(44));
        b.setMinimumWidth(dp(44));
        b.setMinHeight(dp(44));
        b.setMinimumHeight(dp(44));
        b.setPadding(dp(6), dp(4), dp(6), dp(4));
        b.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, dp(44));
        lp.leftMargin = dp(6);
        row.addView(b, lp);
        return b;
    }

    private IconButtonView iconBtn(LinearLayout row, IconButtonView.Icon icon, Runnable action) {
        IconButtonView b = new IconButtonView(this, icon);
        b.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, dp(48), 1);
        lp.setMargins(dp(3), 0, dp(3), 0);
        row.addView(b, lp);
        return b;
    }

    private TextView abChip(LinearLayout row, String text, int color, Runnable action) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(color);
        tv.setTextSize(12);
        tv.setTypeface(Typeface.MONOSPACE);
        tv.setGravity(Gravity.CENTER);
        tv.setBackground(abChipBg(color, false));
        tv.setMinWidth(dp(40));
        tv.setMinimumWidth(dp(40));
        tv.setMinHeight(dp(36));
        tv.setMinimumHeight(dp(36));
        tv.setPadding(dp(8), dp(4), dp(8), dp(4));
        tv.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, dp(36));
        lp.leftMargin = dp(6);
        row.addView(tv, lp);
        return tv;
    }

    /** Retro-styled track list adapter with tabular track numbers, 48dp rows, and active playback accent. */
    private final class TrackListAdapter extends BaseAdapter {
        @Override public int getCount() { return displayTitles.size(); }
        @Override public Object getItem(int position) { return displayTitles.get(position); }
        @Override public long getItemId(int position) { return position; }

        @Override
        public View getView(int position, View convertView, ViewGroup parent) {
            RowHolder h;
            if (convertView == null) {
                LinearLayout row = new LinearLayout(MainActivity.this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setMinimumHeight(dp(48));

                View bar = new View(MainActivity.this);
                row.addView(bar, new LinearLayout.LayoutParams(dp(3), -1));

                TextView idx = new TextView(MainActivity.this);
                idx.setTypeface(Typeface.MONOSPACE);
                idx.setTextSize(12);
                idx.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
                idx.setPadding(dp(8), 0, dp(8), 0);
                row.addView(idx, new LinearLayout.LayoutParams(dp(42), -2));

                TextView title = new TextView(MainActivity.this);
                title.setTextSize(14);
                title.setSingleLine(true);
                title.setEllipsize(TextUtils.TruncateAt.END);
                title.setPadding(0, dp(10), dp(12), dp(10));
                row.addView(title, new LinearLayout.LayoutParams(0, -2, 1));

                h = new RowHolder(row, bar, idx, title);
                row.setTag(h);
                convertView = row;
            } else {
                h = (RowHolder) convertView.getTag();
            }

            int realIdx = isSearchActive() && position < filteredIndices.size()
                ? filteredIndices.get(position) : position;
            boolean isPlayingTrack = false;
            if (lastMediaId != null && realIdx >= 0 && realIdx < tracks.size()) {
                isPlayingTrack = lastMediaId.equals(tracks.get(realIdx).url);
            }

            h.root.setBackgroundColor(isPlayingTrack
                ? COL_ROW_PLAYING
                : (position % 2 == 1 ? COL_ROW_ODD : COL_ROW_EVEN));
            h.accentBar.setBackgroundColor(isPlayingTrack ? COL_ACCENT : 0x00000000);

            if (isPlayingTrack) {
                h.indexView.setText(isCurrentlyPlaying ? ">" : "||");
                h.indexView.setTextColor(COL_ACCENT);
                h.titleView.setTextColor(COL_TEXT_PRIMARY);
                h.titleView.setTypeface(Typeface.DEFAULT_BOLD);
            } else {
                h.indexView.setText(String.valueOf(realIdx + 1));
                h.indexView.setTextColor(COL_TEXT_MUTED);
                h.titleView.setTextColor(COL_TEXT_PRIMARY);
                h.titleView.setTypeface(Typeface.DEFAULT);
            }
            h.titleView.setText(displayTitles.get(position));
            return convertView;
        }
    }

    private static final class RowHolder {
        final LinearLayout root;
        final View accentBar;
        final TextView indexView;
        final TextView titleView;

        RowHolder(LinearLayout root, View accentBar, TextView indexView, TextView titleView) {
            this.root = root;
            this.accentBar = accentBar;
            this.indexView = indexView;
            this.titleView = titleView;
        }
    }
}
