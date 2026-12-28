package dev.sapi.ecomusic;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Handler;
import android.view.View;
import android.widget.ImageView;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import okhttp3.Request;
import okhttp3.Response;

/**
 * Low-RAM asynchronous thumbnail loader (RGB_565, 512 KiB cap, generation-guarded).
 */
public final class ThumbnailLoader {
    private static final int MAX_THUMB_BYTES = 512 * 1024;

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Handler uiHandler;
    private final ImageView target;
    private String currentUrl = null;
    private Future<?> activeTask = null;
    private int generation = 0;
    private boolean released = false;

    public ThumbnailLoader(ImageView target, Handler uiHandler) {
        this.target = target;
        this.uiHandler = uiHandler;
    }

    public void load(final String thumbUrl) {
        if (released || thumbUrl == null || !Urls.isSafeHttpsUrl(thumbUrl)) {
            clear();
            return;
        }
        if (thumbUrl.equals(currentUrl)) return;
        if (activeTask != null) activeTask.cancel(true);
        currentUrl = thumbUrl;
        final int token = ++generation;
        activeTask = worker.submit(() -> {
            Bitmap decoded = fetchBitmap(thumbUrl);
            uiHandler.post(() -> {
                if (released || token != generation || !thumbUrl.equals(currentUrl)) {
                    if (decoded != null) decoded.recycle();
                    return;
                }
                if (decoded != null) {
                    target.setImageBitmap(decoded);
                    target.setVisibility(View.VISIBLE);
                } else {
                    target.setImageDrawable(null);
                    target.setVisibility(View.GONE);
                }
            });
        });
    }

    public void clear() {
        generation++;
        currentUrl = null;
        if (activeTask != null) {
            activeTask.cancel(true);
            activeTask = null;
        }
        if (target != null) {
            target.setImageDrawable(null);
            target.setVisibility(View.GONE);
        }
    }

    public void release() {
        released = true;
        clear();
        worker.shutdownNow();
    }

    private static Bitmap fetchBitmap(String thumbUrl) {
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
}
