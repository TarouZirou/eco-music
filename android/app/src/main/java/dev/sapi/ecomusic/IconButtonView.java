package dev.sapi.ecomusic;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/**
 * Crisp retro bevel icon button drawing transport/shuffle/repeat/volume symbols directly on Canvas.
 * Guarantees distinct Play (▶) vs Play/Pause (▶❚❚ / ❚❚) symbols, visible focus ring, pressed feedback,
 * and WCAG AA contrast.
 */
public final class IconButtonView extends View {
    public enum Icon {
        PLAY, PREV, PLAY_PAUSE, PAUSE, NEXT, STOP,
        SHUFFLE, REPEAT, REPEAT_ONE, REPEAT_AB,
        VOL_HIGH, VOL_MUTE
    }

    private static final int BG_NORMAL = 0xFF1F2C26;
    private static final int BG_PRESSED = 0xFF15201B;
    private static final int BG_ACTIVE = 0xFF173628;
    private static final int BG_DISABLED = 0xFF151D19;
    private static final int BEVEL_LIGHT = 0xFF476054;
    private static final int BEVEL_DARK = 0xFF0A100D;
    private static final int FG_NORMAL = 0xFFEAF7EE;
    private static final int FG_ACTIVE = 0xFF4EE068;
    private static final int FG_DISABLED = 0xFF5A6D63;
    private static final int FOCUS_RING = 0xFF4EE068;

    private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private Icon icon;
    private boolean active = false;

    public IconButtonView(Context context, Icon icon) {
        super(context);
        this.icon = icon;
        setClickable(true);
        setFocusable(true);
        fillPaint.setStyle(Paint.Style.FILL);
        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setStrokeCap(Paint.Cap.SQUARE);
    }

    public void setIcon(Icon icon) {
        if (this.icon != icon) {
            this.icon = icon;
            invalidate();
        }
    }

    public void setActive(boolean active) {
        if (this.active != active) {
            this.active = active;
            setSelected(active);
            invalidate();
        }
    }

    @Override
    protected void drawableStateChanged() {
        super.drawableStateChanged();
        invalidate();
    }

    @Override
    protected void onDraw(Canvas c) {
        float d = getResources().getDisplayMetrics().density;
        float w = getWidth();
        float h = getHeight();
        boolean enabled = isEnabled();
        boolean pressed = enabled && isPressed();
        boolean sunken = enabled && (active || pressed);

        // Background + retro 1.5dp bevel
        int bg = !enabled ? BG_DISABLED : (pressed ? BG_PRESSED : (active ? BG_ACTIVE : BG_NORMAL));
        fillPaint.setColor(bg);
        c.drawRect(0, 0, w, h, fillPaint);

        float b = Math.max(1f, d * 1.5f);
        int topCol = sunken ? BEVEL_DARK : BEVEL_LIGHT;
        int botCol = sunken ? BEVEL_LIGHT : BEVEL_DARK;
        fillPaint.setColor(topCol);
        c.drawRect(0, 0, w, b, fillPaint);
        c.drawRect(0, 0, b, h, fillPaint);
        fillPaint.setColor(botCol);
        c.drawRect(0, h - b, w, h, fillPaint);
        c.drawRect(w - b, 0, w, h, fillPaint);

        // Visible keyboard/D-pad focus indicator inside bevel
        if (enabled && isFocused()) {
            strokePaint.setColor(FOCUS_RING);
            strokePaint.setStrokeWidth(Math.max(1.5f, d * 1.5f));
            float inset = b + d * 1.5f;
            c.drawRect(inset, inset, w - inset, h - inset, strokePaint);
        }

        int fg = !enabled ? FG_DISABLED : (active ? FG_ACTIVE : FG_NORMAL);
        fillPaint.setColor(fg);
        strokePaint.setColor(fg);
        strokePaint.setStrokeWidth(Math.max(1.5f, d * 1.8f));

        float cx = w * 0.5f + (sunken ? d * 0.5f : 0f);
        float cy = h * 0.5f + (sunken ? d * 0.5f : 0f) - (active && enabled ? d * 1.5f : 0f);
        float u = Math.min(w, h) * 0.036f;

        switch (icon) {
            case PLAY:
                tri(c, cx - 4 * u, cy - 5.5f * u, cx + 5.5f * u, cy, cx - 4 * u, cy + 5.5f * u);
                break;
            case PREV:
                c.drawRect(cx - 5.5f * u, cy - 5 * u, cx - 3.5f * u, cy + 5 * u, fillPaint);
                tri(c, cx + 5 * u, cy - 5 * u, cx - 2.5f * u, cy, cx + 5 * u, cy + 5 * u);
                break;
            case PLAY_PAUSE:
                tri(c, cx - 7 * u, cy - 4.5f * u, cx - 0.5f * u, cy, cx - 7 * u, cy + 4.5f * u);
                c.drawRect(cx + 1.5f * u, cy - 4.5f * u, cx + 3.5f * u, cy + 4.5f * u, fillPaint);
                c.drawRect(cx + 5 * u, cy - 4.5f * u, cx + 7 * u, cy + 4.5f * u, fillPaint);
                break;
            case PAUSE:
                c.drawRect(cx - 4.5f * u, cy - 5 * u, cx - 1.5f * u, cy + 5 * u, fillPaint);
                c.drawRect(cx + 1.5f * u, cy - 5 * u, cx + 4.5f * u, cy + 5 * u, fillPaint);
                break;
            case NEXT:
                tri(c, cx - 5 * u, cy - 5 * u, cx + 2.5f * u, cy, cx - 5 * u, cy + 5 * u);
                c.drawRect(cx + 3.5f * u, cy - 5 * u, cx + 5.5f * u, cy + 5 * u, fillPaint);
                break;
            case STOP:
                c.drawRect(cx - 4.5f * u, cy - 4.5f * u, cx + 4.5f * u, cy + 4.5f * u, fillPaint);
                break;
            case SHUFFLE:
                c.drawLine(cx - 6.5f * u, cy - 3.5f * u, cx - 2.5f * u, cy - 3.5f * u, strokePaint);
                c.drawLine(cx - 2.5f * u, cy - 3.5f * u, cx + 2 * u, cy + 3.5f * u, strokePaint);
                c.drawLine(cx + 2 * u, cy + 3.5f * u, cx + 5 * u, cy + 3.5f * u, strokePaint);
                c.drawLine(cx - 6.5f * u, cy + 3.5f * u, cx - 2.5f * u, cy + 3.5f * u, strokePaint);
                c.drawLine(cx - 2.5f * u, cy + 3.5f * u, cx + 2 * u, cy - 3.5f * u, strokePaint);
                c.drawLine(cx + 2 * u, cy - 3.5f * u, cx + 5 * u, cy - 3.5f * u, strokePaint);
                tri(c, cx + 3.5f * u, cy - 6 * u, cx + 7 * u, cy - 3.5f * u, cx + 3.5f * u, cy - 1 * u);
                tri(c, cx + 3.5f * u, cy + 1 * u, cx + 7 * u, cy + 3.5f * u, cx + 3.5f * u, cy + 6 * u);
                break;
            case REPEAT:
            case REPEAT_ONE:
            case REPEAT_AB: {
                float yt = cy - 4 * u, yb = cy + 4 * u, xl = cx - 6 * u, xr = cx + 6 * u;
                c.drawLine(xl, cy - 0.5f * u, xl, yt, strokePaint);
                c.drawLine(xl, yt, xr - 2 * u, yt, strokePaint);
                tri(c, xr - 3.5f * u, yt - 2.5f * u, xr + 0.5f * u, yt, xr - 3.5f * u, yt + 2.5f * u);
                c.drawLine(xr, cy + 0.5f * u, xr, yb, strokePaint);
                c.drawLine(xr, yb, xl + 2 * u, yb, strokePaint);
                tri(c, xl + 3.5f * u, yb - 2.5f * u, xl - 0.5f * u, yb, xl + 3.5f * u, yb + 2.5f * u);
                if (icon == Icon.REPEAT_ONE) {
                    c.drawRect(cx - 0.6f * u, cy - 2.5f * u, cx + 1.0f * u, cy + 2.5f * u, fillPaint);
                    c.drawRect(cx - 2.0f * u, cy - 1.6f * u, cx - 0.6f * u, cy - 0.4f * u, fillPaint);
                    c.drawRect(cx - 2.0f * u, cy + 1.5f * u, cx + 2.4f * u, cy + 2.5f * u, fillPaint);
                } else if (icon == Icon.REPEAT_AB) {
                    fillPaint.setColor(AbSeekBarView.COL_AB_START);
                    c.drawRect(cx - 3.8f * u, cy - 2.2f * u, cx - 1.4f * u, cy + 2.2f * u, fillPaint);
                    fillPaint.setColor(fg);
                    c.drawRect(cx - 1.0f * u, cy - 0.6f * u, cx + 1.0f * u, cy + 0.6f * u, fillPaint);
                    fillPaint.setColor(AbSeekBarView.COL_AB_END);
                    c.drawRect(cx + 1.4f * u, cy - 2.2f * u, cx + 3.8f * u, cy + 2.2f * u, fillPaint);
                    fillPaint.setColor(fg);
                }
                break;
            }
            case VOL_HIGH:
            case VOL_MUTE:
                c.drawRect(cx - 6 * u, cy - 2.5f * u, cx - 3 * u, cy + 2.5f * u, fillPaint);
                path.reset();
                path.moveTo(cx - 3.5f * u, cy - 2.5f * u);
                path.lineTo(cx + 0.5f * u, cy - 5.5f * u);
                path.lineTo(cx + 0.5f * u, cy + 5.5f * u);
                path.lineTo(cx - 3.5f * u, cy + 2.5f * u);
                path.close();
                c.drawPath(path, fillPaint);
                if (icon == Icon.VOL_HIGH) {
                    c.drawLine(cx + 2.5f * u, cy - 2.5f * u, cx + 3.8f * u, cy, strokePaint);
                    c.drawLine(cx + 3.8f * u, cy, cx + 2.5f * u, cy + 2.5f * u, strokePaint);
                    c.drawLine(cx + 5 * u, cy - 4.5f * u, cx + 6.5f * u, cy, strokePaint);
                    c.drawLine(cx + 6.5f * u, cy, cx + 5 * u, cy + 4.5f * u, strokePaint);
                } else {
                    c.drawLine(cx + 2.5f * u, cy - 3 * u, cx + 6.5f * u, cy + 3 * u, strokePaint);
                    c.drawLine(cx + 6.5f * u, cy - 3 * u, cx + 2.5f * u, cy + 3 * u, strokePaint);
                }
                break;
        }

        if (active && enabled) {
            fillPaint.setColor(FG_ACTIVE);
            c.drawRect(w * 0.5f - d * 4f, h - d * 4.5f, w * 0.5f + d * 4f, h - d * 2.5f, fillPaint);
        }
    }

    private void tri(Canvas c, float x1, float y1, float x2, float y2, float x3, float y3) {
        path.reset();
        path.moveTo(x1, y1);
        path.lineTo(x2, y2);
        path.lineTo(x3, y3);
        path.close();
        c.drawPath(path, fillPaint);
    }
}
