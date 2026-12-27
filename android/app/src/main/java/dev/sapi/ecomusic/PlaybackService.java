package dev.sapi.ecomusic;

import android.app.PendingIntent;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.datasource.DefaultDataSource;
import androidx.media3.datasource.DefaultHttpDataSource;
import androidx.media3.datasource.ResolvingDataSource;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;
import androidx.media3.exoplayer.trackselection.DefaultTrackSelector;
import androidx.media3.exoplayer.upstream.DefaultAllocator;
import androidx.media3.session.MediaSession;
import androidx.media3.session.MediaSessionService;
import androidx.media3.session.SessionCommand;
import androidx.media3.session.SessionResult;
import com.google.common.util.concurrent.Futures;
import com.google.common.util.concurrent.ListenableFuture;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

@androidx.annotation.OptIn(markerClass = androidx.media3.common.util.UnstableApi.class)
public final class PlaybackService extends MediaSessionService {
    public static final String ACTION_SET_AB_LOOP = "dev.sapi.ecomusic.SET_AB_LOOP";
    public static final String EXTRA_AB_START_MS = "a_ms";
    public static final String EXTRA_AB_END_MS = "b_ms";

    private ExoPlayer player;
    private MediaSession session;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private Future<?> prefetch;
    private int retries = 0, generation = 0;
    private long abStartMs = -1;
    private long abEndMs = -1;

    private final Runnable abPoll = new Runnable() {
        @Override public void run() {
            if (player == null || abStartMs < 0 || abEndMs <= abStartMs + 200) return;
            if (player.isPlaying() && player.getCurrentPosition() >= abEndMs) {
                player.seekTo(abStartMs);
            }
            handler.postDelayed(this, 100);
        }
    };

    private void updateAbLoop(long startMs, long endMs) {
        handler.removeCallbacks(abPoll);
        if (startMs >= 0 && endMs > startMs + 200) {
            abStartMs = startMs;
            abEndMs = endMs;
            if (player != null && player.getCurrentPosition() >= abEndMs) {
                player.seekTo(abStartMs);
            }
            handler.postDelayed(abPoll, 100);
        } else {
            abStartMs = -1;
            abEndMs = -1;
        }
    }

    @Override public void onCreate() {
        super.onCreate();
        var http = new DefaultHttpDataSource.Factory()
            .setUserAgent("Mozilla/5.0 EcoMusic/0.5")
            .setConnectTimeoutMs(15000).setReadTimeoutMs(20000);
        var upstream = new DefaultDataSource.Factory(this, http);
        var resolving = new ResolvingDataSource.Factory(upstream, spec -> {
            String u = spec.uri.toString();
            if (u.startsWith("content://") || u.startsWith("file://")) return spec;
            return spec.withUri(Extractor.resolve(u));
        });
        var allocator = new DefaultAllocator(true, 32 * 1024);
        var buffers = new DefaultLoadControl.Builder()
            .setAllocator(allocator)
            .setBufferDurationsMs(15000, 90000, 1500, 5000)
            .setTargetBufferBytes(4 * 1024 * 1024)
            .setPrioritizeTimeOverSizeThresholds(false)
            .setBackBuffer(0, false).build();
        var trackSelector = new DefaultTrackSelector(this);
        trackSelector.setParameters(trackSelector.buildUponParameters()
            .setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, true)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true));
        player = new ExoPlayer.Builder(this)
            .setTrackSelector(trackSelector)
            .setMediaSourceFactory(new DefaultMediaSourceFactory(resolving))
            .setLoadControl(buffers).build();
        player.setAudioAttributes(new AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true);
        player.setHandleAudioBecomingNoisy(true);
        player.setWakeMode(C.WAKE_MODE_NETWORK);
        player.addListener(new Player.Listener() {
            @Override public void onMediaItemTransition(MediaItem item, int reason) {
                generation++; retries = 0;
                updateAbLoop(-1, -1);
                warmNext();
            }
            @Override public void onPlayerError(PlaybackException error) {
                final int token = ++generation;
                final int index = player.getCurrentMediaItemIndex();
                final long position = player.getCurrentPosition();
                if (++retries > 3) { player.pause(); return; }
                long delay = (1L << retries) * 1000L;
                handler.postDelayed(() -> {
                    if (token != generation || !player.getPlayWhenReady()) return;
                    Extractor.invalidate();
                    player.seekTo(index, position);
                    player.prepare();
                }, delay);
            }
            @Override public void onPlayWhenReadyChanged(boolean ready, int reason) {
                if (!ready) generation++;
            }
            @Override public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_ENDED) {
                    if (abStartMs >= 0 && abEndMs > abStartMs + 200) {
                        player.seekTo(abStartMs);
                        player.play();
                    } else {
                        player.pause();
                    }
                }
            }
        });
        PendingIntent activity = PendingIntent.getActivity(this, 0,
            new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        SessionCommand abCmd = new SessionCommand(ACTION_SET_AB_LOOP, Bundle.EMPTY);
        session = new MediaSession.Builder(this, player).setSessionActivity(activity)
            .setCallback(new MediaSession.Callback() {
                @Override public MediaSession.ConnectionResult onConnect(MediaSession s, MediaSession.ControllerInfo c) {
                    if (!getPackageName().equals(c.getPackageName()) && !c.isTrusted())
                        return MediaSession.ConnectionResult.reject();
                    var sessionCmds = MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS
                        .buildUpon().add(abCmd).build();
                    return MediaSession.ConnectionResult.accept(
                        sessionCmds, MediaSession.ConnectionResult.DEFAULT_PLAYER_COMMANDS);
                }
                @Override public ListenableFuture<SessionResult> onCustomCommand(
                        MediaSession s, MediaSession.ControllerInfo c, SessionCommand cmd, Bundle args) {
                    if (ACTION_SET_AB_LOOP.equals(cmd.customAction)) {
                        long a = args != null ? args.getLong(EXTRA_AB_START_MS, -1) : -1;
                        long b = args != null ? args.getLong(EXTRA_AB_END_MS, -1) : -1;
                        updateAbLoop(a, b);
                        return Futures.immediateFuture(new SessionResult(SessionResult.RESULT_SUCCESS));
                    }
                    return MediaSession.Callback.super.onCustomCommand(s, c, cmd, args);
                }
                @Override public ListenableFuture<List<MediaItem>> onAddMediaItems(MediaSession s,
                        MediaSession.ControllerInfo c, List<MediaItem> items) {
                    List<MediaItem> safe = new ArrayList<>();
                    try {
                        for (MediaItem item : items) {
                            String id = item.mediaId;
                            String normalized = validateMediaId(id);
                            MediaItem.Builder mb = new MediaItem.Builder()
                                .setMediaId(normalized).setUri(normalized)
                                .setMediaMetadata(item.mediaMetadata);
                            if (!normalized.startsWith("content://") && !normalized.startsWith("file://")) {
                                mb.setMimeType(MimeTypes.AUDIO_UNKNOWN);
                            }
                            safe.add(mb.build());
                        }
                    } catch (RuntimeException e) { return Futures.immediateFailedFuture(e); }
                    return Futures.immediateFuture(safe);
                }
            }).build();
    }

    private static String validateMediaId(String id) {
        if (id == null || id.isEmpty()) throw new IllegalArgumentException("Empty mediaId");
        if (id.startsWith("eco-search://") || id.startsWith("content://") || id.startsWith("file://")) {
            return id;
        }
        if (Urls.isSafeHttpsUrl(id)) {
            return id;
        }
        return Urls.track(id);
    }

    private void warmNext() {
        if (prefetch != null) prefetch.cancel(true);
        int next = player.getNextMediaItemIndex();
        if (next == C.INDEX_UNSET) return;
        String url = player.getMediaItemAt(next).mediaId;
        if (url.startsWith("content://") || url.startsWith("file://")) return;
        prefetch = worker.submit(() -> {
            try { Extractor.resolve(url); } catch (Exception ignored) { }
        });
    }

    @Override public MediaSession onGetSession(MediaSession.ControllerInfo c) { return session; }

    @Override public void onTaskRemoved(Intent rootIntent) {
        if (!player.getPlayWhenReady() || player.getMediaItemCount() == 0 || player.getPlaybackState() == Player.STATE_ENDED) stopSelf();
    }

    @Override public void onDestroy() {
        generation++;
        handler.removeCallbacksAndMessages(null);
        worker.shutdownNow();
        if (session != null) session.release();
        if (player != null) player.release();
        super.onDestroy();
    }
}
