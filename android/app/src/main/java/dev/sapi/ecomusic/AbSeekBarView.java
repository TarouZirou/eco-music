package dev.sapi.ecomusic;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.MotionEvent;
import android.view.View;

/**
 * Retro LCD LED-segment seek bar with interactive Red A (start) and Blue B (end) loop markers.
 * Draws a crisp 20dp LCD track centered inside a generous 44dp+ touch target for thumb precision.
 */
public final class AbSeekBarView extends View {
    public interface Listener {
        void onSeek(long targetMs);
        void onAbChanged(long startMs, long endMs, boolean committed);
    }

    private static final int COL_BG = 0xFF101713;
    private static final int COL_BORDER_DARK = 0xFF070B08;
    private static final int COL_BORDER_LIGHT = 0xFF31473B;
    private static final int COL_DIM = 0xFF283D2F;
    private static final int COL_AB_DIM = 0xFF335E4B;
    private static final int COL_GREEN = 0xFF4EE068;
    private static final int COL_KNOB = 0xFFEAF7EE;
    public static final int COL_AB_START = 0xFFFF5252; // WCAG AA Red on LCD
    public static final int COL_AB_END = 0xFF5AA0FF;   // WCAG AA Blue on LCD

    private final Paint paint = new Paint();
    private long positionMs = 0;
    private long durationMs = 0;
    private long abStartMs = -1;
    private long abEndMs = -1;
    private long scrubMs = -1;
    private int dragMode = 0; // 0=none, 1=seek, 2=A, 3=B
    private Listener listener;

    public AbSeekBarView(Context context) {
        super(context);
        setFocusable(true);
        paint.setAntiAlias(false);
        paint.setStyle(Paint.Style.FILL);
    }

    public void setListener(Listener l) {
        this.listener = l;
    }

    public void setProgress(long posMs, long durMs) {
        if (dragMode != 1) {
            this.positionMs = Math.max(0, posMs);
        }
        this.durationMs = Math.max(0, durMs);
        invalidate();
    }

    public void setAbRange(long startMs, long endMs) {
        this.abStartMs = startMs;
        this.abEndMs = endMs;
        invalidate();
    }

    public long getAbStartMs() { return abStartMs; }
    public long getAbEndMs() { return abEndMs; }
    public long getDisplayPositionMs() { return scrubMs >= 0 ? scrubMs : positionMs; }

    private float msToX(long ms, float x0, float w) {
        if (durationMs <= 0) return x0;
        float frac = Math.max(0f, Math.min(1f, (float) ms / (float) durationMs));
        return x0 + w * frac;
    }

    private long xToMs(float x, float x0, float w) {
        if (durationMs <= 0 || w <= 1f) return 0;
        float frac = Math.max(0f, Math.min(1f, (x - x0) / w));
        return (long) (frac * durationMs);
    }

    @Override
    protected void onDraw(Canvas c) {
        float d = getResources().getDisplayMetrics().density;
        float w = getWidth();
        float h = getHeight();
        float trackH = Math.min(h - d * 6f, d * 20f);
        float top = Math.max(d * 3f, (h - trackH) * 0.5f);
        float bottom = top + trackH;
        float pad = Math.max(2f, d * 2f);
        float x0 = pad;
        float x1 = Math.max(x0 + 1f, w - pad);
        float y0 = top + pad;
        float y1 = Math.max(y0 + 1f, bottom - pad);
        float innerW = x1 - x0;

        // Sunken LCD track well
        paint.setColor(COL_BG);
        c.drawRect(0, top, w, bottom, paint);
        paint.setColor(isFocused() ? COL_GREEN : COL_BORDER_DARK);
        c.drawRect(0, top, w, top + d, paint);
        c.drawRect(0, top, d, bottom, paint);
        paint.setColor(isFocused() ? COL_GREEN : COL_BORDER_LIGHT);
        c.drawRect(0, bottom - d, w, bottom, paint);
        c.drawRect(w - d, top, w, bottom, paint);

        long disp = scrubMs >= 0 ? scrubMs : positionMs;
        float fillX = msToX(disp, x0, innerW);
        boolean hasSpan = abStartMs >= 0 && abEndMs > abStartMs && durationMs > 500;
        float ax = hasSpan ? msToX(abStartMs, x0, innerW) : -1;
        float bx = hasSpan ? msToX(abEndMs, x0, innerW) : -1;

        float segW = Math.max(3f, d * 4f);
        float gap = Math.max(1f, d);
        for (float x = x0; x + 1f < x1; x += segW + gap) {
            float sx1 = Math.min(x + segW, x1);
            boolean inAb = hasSpan && sx1 > ax && x < bx;
            if (x < fillX) paint.setColor(COL_GREEN);
            else if (inAb) paint.setColor(COL_AB_DIM);
            else paint.setColor(COL_DIM);
            c.drawRect(x, y0 + d, sx1, y1 - d, paint);
        }

        if (hasSpan) {
            paint.setColor(COL_KNOB);
            c.drawRect(ax, y0, bx, y0 + d, paint);
            c.drawRect(ax, y1 - d, bx, y1, paint);
        }

        if (durationMs > 500) {
            float kw = Math.max(2.5f, d * 2.5f);
            float kx = Math.max(x0 + kw, Math.min(x1 - kw, fillX));
            paint.setColor(COL_KNOB);
            c.drawRect(kx - kw * 0.5f, top + d, kx + kw * 0.5f, bottom - d, paint);
        }

        // Red Start A marker with protruding top handle tab
        if (abStartMs >= 0 && durationMs > 500) {
            float mx = Math.max(x0 + d, Math.min(x1 - d, msToX(abStartMs, x0, innerW)));
            paint.setColor(COL_AB_START);
            c.drawRect(mx - d * 1.5f, top - d * 3f, mx + d * 1.5f, bottom, paint);
            c.drawRect(mx - d * 4f, top - d * 4f, mx + d * 4f, top + d * 2f, paint);
        }
        // Blue End B marker with protruding bottom handle tab
        if (abEndMs >= 0 && durationMs > 500) {
            float mx = Math.max(x0 + d, Math.min(x1 - d, msToX(abEndMs, x0, innerW)));
            paint.setColor(COL_AB_END);
            c.drawRect(mx - d * 1.5f, top, mx + d * 1.5f, bottom + d * 3f, paint);
            c.drawRect(mx - d * 4f, bottom - d * 2f, mx + d * 4f, bottom + d * 4f, paint);
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent ev) {
        if (durationMs <= 500) return false;
        float d = getResources().getDisplayMetrics().density;
        float x0 = Math.max(2f, d * 2f);
        float innerW = Math.max(1f, getWidth() - x0 * 2f);
        float touchSlop = d * 24f;
        float tx = ev.getX();

        switch (ev.getActionMasked()) {
            case MotionEvent.ACTION_DOWN: {
                getParent().requestDisallowInterceptTouchEvent(true);
                boolean hitA = abStartMs >= 0 && Math.abs(tx - msToX(abStartMs, x0, innerW)) <= touchSlop;
                boolean hitB = abEndMs >= 0 && Math.abs(tx - msToX(abEndMs, x0, innerW)) <= touchSlop;
                if (hitA && (!hitB || tx <= msToX(abStartMs, x0, innerW))) {
                    dragMode = 2;
                } else if (hitB) {
                    dragMode = 3;
                } else {
                    dragMode = 1;
                    scrubMs = xToMs(tx, x0, innerW);
                }
                invalidate();
                return true;
            }
            case MotionEvent.ACTION_MOVE: {
                long t = xToMs(tx, x0, innerW);
                if (dragMode == 1) {
                    scrubMs = t;
                } else if (dragMode == 2) {
                    if (abEndMs >= 0 && t > abEndMs) {
                        abStartMs = abEndMs;
                        abEndMs = t;
                        dragMode = 3;
                    } else {
                        abStartMs = t;
                    }
                    if (listener != null) listener.onAbChanged(abStartMs, abEndMs, false);
                } else if (dragMode == 3) {
                    if (abStartMs >= 0 && t < abStartMs) {
                        abEndMs = abStartMs;
                        abStartMs = t;
                        dragMode = 2;
                    } else {
                        abEndMs = t;
                    }
                    if (listener != null) listener.onAbChanged(abStartMs, abEndMs, false);
                }
                invalidate();
                return true;
            }
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL: {
                if (dragMode == 1) {
                    long target = scrubMs >= 0 ? scrubMs : xToMs(tx, x0, innerW);
                    scrubMs = -1;
                    positionMs = target;
                    if (listener != null) listener.onSeek(target);
                } else if (dragMode == 2 || dragMode == 3) {
                    if (listener != null) listener.onAbChanged(abStartMs, abEndMs, true);
                }
                dragMode = 0;
                invalidate();
                return true;
            }
            default:
                return super.onTouchEvent(ev);
        }
    }
}
