package dev.sapi.ecomusic;

import android.os.Handler;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.PlayerMessage;

/**
 * Low-latency A-B loop controller backed by ExoPlayer's playback-clock {@link PlayerMessage}.
 *
 * <p>Scheduling a persistent {@link PlayerMessage} at {@code endMs} fires on ExoPlayer's playback
 * clock without 100ms UI-thread polling lag or Doze timer throttling when the screen is off.
 * A lightweight safety guard complements it for manual seeks past B and tracks ending right at B.
 */
@UnstableApi
public final class AbLoopController implements PlayerMessage.Target {
    public static final long MIN_SPAN_MS = 200L;
    private static final long GUARD_INTERVAL_MS = 50L;

    private final ExoPlayer player;
    private final Handler handler;
    private long startMs = -1L;
    private long endMs = -1L;
    private PlayerMessage boundaryMessage = null;
    private int armedMediaIndex = -1;

    private final Runnable guardTick = new Runnable() {
        @Override public void run() {
            if (!isActive()) return;
            if (player.isPlaying()) {
                long pos = player.getCurrentPosition();
                if (pos >= endMs) {
                    jumpToStart();
                }
                handler.postDelayed(this, GUARD_INTERVAL_MS);
            }
        }
    };

    public AbLoopController(ExoPlayer player, Handler mainHandler) {
        this.player = player;
        this.handler = mainHandler;
    }

    public boolean isActive() {
        return startMs >= 0L && endMs > startMs + MIN_SPAN_MS;
    }

    public long getStartMs() { return startMs; }
    public long getEndMs() { return endMs; }

    public void setRange(long newStartMs, long newEndMs) {
        cancelMessage();
        handler.removeCallbacks(guardTick);
        if (newStartMs >= 0L && newEndMs > newStartMs + MIN_SPAN_MS) {
            this.startMs = newStartMs;
            this.endMs = newEndMs;
            armMessage();
            if (player.getPlaybackState() != Player.STATE_IDLE && player.getCurrentPosition() >= endMs) {
                jumpToStart();
            }
            if (player.isPlaying()) {
                handler.postDelayed(guardTick, GUARD_INTERVAL_MS);
            }
        } else {
            this.startMs = -1L;
            this.endMs = -1L;
        }
    }

    public void clear() {
        setRange(-1L, -1L);
    }

    public void onMediaItemTransition() {
        clear();
    }

    public void onTimelineChanged() {
        if (!isActive()) return;
        int cur = player.getCurrentMediaItemIndex();
        if (cur != armedMediaIndex || boundaryMessage == null) {
            cancelMessage();
            armMessage();
        }
    }

    public void onIsPlayingChanged(boolean isPlaying) {
        handler.removeCallbacks(guardTick);
        if (isPlaying && isActive()) {
            if (boundaryMessage == null) {
                armMessage();
            }
            if (player.getCurrentPosition() >= endMs) {
                jumpToStart();
            }
            handler.postDelayed(guardTick, GUARD_INTERVAL_MS);
        }
    }

    /** Handles track-end loop when point B sits at or near the track duration. Returns true if looped. */
    public boolean handlePlaybackEnded() {
        if (!isActive()) return false;
        jumpToStart();
        player.play();
        return true;
    }

    public void release() {
        cancelMessage();
        handler.removeCallbacks(guardTick);
        startMs = -1L;
        endMs = -1L;
    }

    @Override
    public void handleMessage(int messageType, Object payload) {
        if (!isActive()) return;
        if (player.getPlaybackState() == Player.STATE_IDLE) return;
        if (player.getCurrentPosition() >= endMs - 40L) {
            jumpToStart();
        }
    }

    private void jumpToStart() {
        player.seekTo(startMs);
    }

    private void armMessage() {
        if (!isActive()) return;
        int count = player.getCurrentTimeline().getWindowCount();
        int idx = player.getCurrentMediaItemIndex();
        if (count <= 0 || idx < 0 || idx >= count) return;
        armedMediaIndex = idx;
        boundaryMessage = player.createMessage(this)
            .setLooper(player.getApplicationLooper())
            .setPosition(idx, endMs)
            .setDeleteAfterDelivery(false)
            .send();
    }

    private void cancelMessage() {
        if (boundaryMessage != null) {
            boundaryMessage.cancel();
            boundaryMessage = null;
        }
        armedMediaIndex = -1;
    }
}
