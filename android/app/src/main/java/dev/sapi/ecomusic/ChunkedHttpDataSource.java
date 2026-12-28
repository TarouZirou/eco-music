package dev.sapi.ecomusic;

import android.net.Uri;
import androidx.media3.common.C;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.BaseDataSource;
import androidx.media3.datasource.DataSource;
import androidx.media3.datasource.DataSpec;
import java.io.ByteArrayOutputStream;
import java.io.EOFException;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import okhttp3.Call;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Bounded HTTP Range chunked DataSource backed by OkHttp and an optional active-track RAM cache.
 *
 * <p>YouTube's {@code googlevideo.com} CDN throttles open-ended progressive HTTP GET requests
 * after an initial burst, and idle long-lived sockets get silently dropped by mobile/NAT timeouts.
 * Fetching in explicit 512 KiB HTTP Range chunks keeps transfers unthrottled, returns connections
 * cleanly to OkHttp's keep-alive pool between chunks, transparently retries transient mid-stream
 * network errors at the exact byte offset, and caches completed chunks in RAM so A-B repeats and
 * seek scrubbing complete instantaneously with zero network round-trips.
 */
@UnstableApi
public final class ChunkedHttpDataSource extends BaseDataSource {
    public static final long DEFAULT_CHUNK_BYTES = 512L * 1024L;
    private static final int MAX_CHUNK_RETRIES = 3;
    private static final Pattern CONTENT_RANGE_PATTERN =
        Pattern.compile("bytes\\s+(?:(\\d+)-(\\d+)|\\*)/(\\d+|\\*)");

    public static final class Factory implements DataSource.Factory {
        private final OkHttpClient client;
        private final String userAgent;
        private final long chunkBytes;
        private final TrackChunkCache cache;

        public Factory(OkHttpClient client, String userAgent) {
            this(client, userAgent, DEFAULT_CHUNK_BYTES, null);
        }

        public Factory(OkHttpClient client, String userAgent, TrackChunkCache cache) {
            this(client, userAgent, DEFAULT_CHUNK_BYTES, cache);
        }

        public Factory(OkHttpClient client, String userAgent, long chunkBytes, TrackChunkCache cache) {
            this.client = client;
            this.userAgent = userAgent;
            this.chunkBytes = Math.max(64L * 1024L, chunkBytes);
            this.cache = cache;
        }

        @Override public DataSource createDataSource() {
            return new ChunkedHttpDataSource(client, userAgent, chunkBytes, cache);
        }
    }

    private final OkHttpClient client;
    private final String userAgent;
    private final long chunkBytes;
    private final TrackChunkCache cache;

    private DataSpec dataSpec;
    private Uri uri;
    private String cacheKey;
    private Call activeCall;
    private Response activeResponse;
    private InputStream activeStream;
    private ByteArrayOutputStream chunkAccum;
    private long activeChunkStart = -1L;
    private Map<String, List<String>> responseHeaders = Collections.emptyMap();

    private boolean opened;
    private boolean rangeSupported;
    private long currentPosition;
    private long requestedEnd; // exclusive, or C.LENGTH_UNSET
    private long totalLength;  // total resource bytes, or C.LENGTH_UNSET
    private long chunkBytesRemaining; // bytes left in activeStream, or C.LENGTH_UNSET
    private long lastChunkBytesRead;
    private int midChunkRetries;

    ChunkedHttpDataSource(OkHttpClient client, String userAgent, long chunkBytes) {
        this(client, userAgent, chunkBytes, null);
    }

    ChunkedHttpDataSource(OkHttpClient client, String userAgent, long chunkBytes, TrackChunkCache cache) {
        super(/* isNetwork= */ true);
        this.client = client;
        this.userAgent = userAgent;
        this.chunkBytes = Math.max(1024L, chunkBytes);
        this.cache = cache;
    }

    @Override public long open(DataSpec spec) throws IOException {
        this.dataSpec = spec;
        this.uri = spec.uri;
        this.cacheKey = (spec.key != null && !spec.key.isEmpty())
            ? spec.key : (spec.uri != null ? spec.uri.toString() : null);
        this.currentPosition = Math.max(0L, spec.position);
        this.requestedEnd = spec.length != C.LENGTH_UNSET
            ? this.currentPosition + spec.length : C.LENGTH_UNSET;
        this.totalLength = parseClen(spec.uri != null ? spec.uri.toString() : null);
        if (this.totalLength == C.LENGTH_UNSET && cache != null && cacheKey != null) {
            long cachedLen = cache.getTotalLength(cacheKey);
            if (cachedLen > 0L) {
                this.totalLength = cachedLen;
            }
        }
        this.rangeSupported = true;
        this.chunkBytesRemaining = C.LENGTH_UNSET;
        this.lastChunkBytesRead = 0L;
        this.midChunkRetries = 0;
        this.chunkAccum = null;
        this.activeChunkStart = -1L;
        this.responseHeaders = Collections.emptyMap();

        transferInitializing(spec);

        if (isAtEnd()) {
            opened = true;
            transferStarted(spec);
            return 0L;
        }

        // Fast path: if the starting byte offset is already cached in RAM, open with zero network I/O.
        if (cache != null && cacheKey != null && cache.find(cacheKey, currentPosition) != null) {
            opened = true;
            transferStarted(spec);
            return remainingLength();
        }

        boolean hasData = openNextChunkWithRetry();
        opened = true;
        transferStarted(spec);
        if (!hasData) {
            return 0L;
        }
        return remainingLength();
    }

    private long remainingLength() {
        long remaining = C.LENGTH_UNSET;
        if (requestedEnd != C.LENGTH_UNSET) {
            remaining = Math.max(0L, requestedEnd - currentPosition);
            if (totalLength != C.LENGTH_UNSET) {
                remaining = Math.min(remaining, Math.max(0L, totalLength - currentPosition));
            }
        } else if (totalLength != C.LENGTH_UNSET) {
            remaining = Math.max(0L, totalLength - currentPosition);
        }
        return remaining;
    }

    @Override public int read(byte[] buffer, int offset, int readLength) throws IOException {
        if (readLength == 0) return 0;

        while (true) {
            if (isAtEnd()) {
                return C.RESULT_END_OF_INPUT;
            }

            // Serve immediately from RAM cache whenever no active network stream is open.
            if (activeStream == null && cache != null && cacheKey != null) {
                TrackChunkCache.Slice hit = cache.find(cacheKey, currentPosition);
                if (hit != null) {
                    int toCopy = Math.min(readLength, hit.length);
                    if (requestedEnd != C.LENGTH_UNSET) {
                        long rem = requestedEnd - currentPosition;
                        if (rem <= 0) return C.RESULT_END_OF_INPUT;
                        toCopy = (int) Math.min(toCopy, rem);
                    }
                    System.arraycopy(hit.data, hit.offset, buffer, offset, toCopy);
                    currentPosition += toCopy;
                    bytesTransferred(toCopy);
                    return toCopy;
                }
            }

            if (activeStream == null) {
                if (!rangeSupported) {
                    return C.RESULT_END_OF_INPUT;
                }
                if (!openNextChunkWithRetry()) {
                    return C.RESULT_END_OF_INPUT;
                }
            }

            int toRead = readLength;
            if (requestedEnd != C.LENGTH_UNSET) {
                long rem = requestedEnd - currentPosition;
                if (rem <= 0) return C.RESULT_END_OF_INPUT;
                toRead = (int) Math.min(toRead, rem);
            }
            if (chunkBytesRemaining != C.LENGTH_UNSET) {
                if (chunkBytesRemaining <= 0) {
                    commitAccumulatedChunk();
                    finishChunkQuietly();
                    continue;
                }
                toRead = (int) Math.min(toRead, chunkBytesRemaining);
            }

            try {
                int n = activeStream.read(buffer, offset, toRead);
                if (n > 0) {
                    if (chunkAccum != null) {
                        chunkAccum.write(buffer, offset, n);
                    }
                    currentPosition += n;
                    lastChunkBytesRead += n;
                    midChunkRetries = 0;
                    if (chunkBytesRemaining != C.LENGTH_UNSET) {
                        chunkBytesRemaining -= n;
                        if (chunkBytesRemaining == 0) {
                            commitAccumulatedChunk();
                            // Release cleanly back to OkHttp's keep-alive pool right after chunk completion.
                            finishChunkQuietly();
                        }
                    }
                    bytesTransferred(n);
                    return n;
                }
                // EOF reached on current chunk stream
                commitAccumulatedChunk();
                finishChunkQuietly();
                if (!rangeSupported || isAtEnd() || lastChunkBytesRead == 0L) {
                    return C.RESULT_END_OF_INPUT;
                }
                // Otherwise loop to seamlessly open the next 512 KiB Range chunk.
            } catch (IOException e) {
                abortChunkQuietly();
                if (rangeSupported && midChunkRetries < MAX_CHUNK_RETRIES && !Thread.currentThread().isInterrupted()) {
                    midChunkRetries++;
                    sleepBackoff(midChunkRetries);
                    continue;
                }
                throw e;
            }
        }
    }

    private void commitAccumulatedChunk() {
        if (cache != null && cacheKey != null && chunkAccum != null && activeChunkStart >= 0L) {
            byte[] bytes = chunkAccum.toByteArray();
            if (bytes.length > 0) {
                cache.put(cacheKey, activeChunkStart, bytes);
            }
        }
        chunkAccum = null;
        activeChunkStart = -1L;
    }

    private boolean isAtEnd() {
        return (requestedEnd != C.LENGTH_UNSET && currentPosition >= requestedEnd)
            || (totalLength != C.LENGTH_UNSET && currentPosition >= totalLength);
    }

    private boolean openNextChunkWithRetry() throws IOException {
        if (isAtEnd()) return false;
        IOException lastError = null;
        for (int attempt = 0; attempt <= MAX_CHUNK_RETRIES; attempt++) {
            if (Thread.currentThread().isInterrupted()) {
                throw new IOException("Chunk request interrupted");
            }
            if (attempt > 0) {
                sleepBackoff(attempt);
            }
            try {
                return openSingleChunk();
            } catch (FileNotFoundException nonRetryable) {
                // Fast-fail on HTTP 403/404/410 so PlaybackService can immediately re-resolve a fresh URL.
                throw nonRetryable;
            } catch (IOException e) {
                abortChunkQuietly();
                lastError = e;
            }
        }
        throw lastError != null ? lastError : new IOException("Chunk request failed");
    }

    private boolean openSingleChunk() throws IOException {
        abortChunkQuietly();
        if (uri == null || dataSpec == null) {
            throw new IOException("DataSource URI missing");
        }
        long chunkEnd = computeChunkEnd(currentPosition, chunkBytes, requestedEnd, totalLength);
        if (chunkEnd < currentPosition) {
            return false;
        }

        Request.Builder rb = new Request.Builder()
            .url(uri.toString())
            .header("User-Agent", userAgent)
            .header("Accept-Encoding", "identity")
            .header("Range", "bytes=" + currentPosition + "-" + chunkEnd);
        for (Map.Entry<String, String> h : dataSpec.httpRequestHeaders.entrySet()) {
            String k = h.getKey();
            String v = h.getValue();
            if (k != null && v != null && !k.equalsIgnoreCase("Range") && !k.equalsIgnoreCase("Accept-Encoding")) {
                rb.header(k, v);
            }
        }

        Call call = client.newCall(rb.build());
        activeCall = call;
        Response response = call.execute();
        activeResponse = response;
        int code = response.code();
        responseHeaders = response.headers().toMultimap();

        if (code == 416) {
            long total = parseTotalFromContentRange(response.header("Content-Range"));
            finishChunkQuietly();
            if (total >= 0) {
                setTotalLength(total);
                if (currentPosition >= total) {
                    return false;
                }
            } else if (opened && totalLength == C.LENGTH_UNSET && currentPosition > 0L) {
                setTotalLength(currentPosition);
                return false;
            }
            throw new FileNotFoundException("HTTP 416 Range Not Satisfiable at " + currentPosition);
        }

        if (code == 403 || code == 404 || code == 410) {
            finishChunkQuietly();
            throw new FileNotFoundException("HTTP " + code + " for audio stream");
        }

        if (code != 206 && code != 200) {
            finishChunkQuietly();
            throw new IOException("HTTP " + code + " fetching audio chunk");
        }

        ResponseBody body = response.body();
        if (body == null) {
            finishChunkQuietly();
            throw new IOException("Empty HTTP response body");
        }

        lastChunkBytesRead = 0L;
        if (code == 206) {
            rangeSupported = true;
            String cr = response.header("Content-Range");
            long total = parseTotalFromContentRange(cr);
            if (total > 0) {
                setTotalLength(total);
            }
            long cl = body.contentLength();
            if (cl >= 0) {
                chunkBytesRemaining = cl;
            } else {
                long span = parseSpanFromContentRange(cr);
                chunkBytesRemaining = span >= 0 ? span : C.LENGTH_UNSET;
            }
            if (cache != null && cacheKey != null
                && chunkBytesRemaining > 0L && chunkBytesRemaining <= chunkBytes) {
                activeChunkStart = currentPosition;
                chunkAccum = new ByteArrayOutputStream((int) chunkBytesRemaining);
            } else {
                activeChunkStart = -1L;
                chunkAccum = null;
            }
            activeStream = body.byteStream();
            return true;
        }

        // 200 OK fallback for servers that ignore Range headers
        rangeSupported = false;
        long cl = body.contentLength();
        if (cl >= 0) {
            setTotalLength(cl);
        }
        InputStream in = body.byteStream();
        if (currentPosition > 0) {
            skipFully(in, currentPosition);
        }
        chunkBytesRemaining = cl >= 0 ? Math.max(0L, cl - currentPosition) : C.LENGTH_UNSET;
        activeChunkStart = -1L;
        chunkAccum = null;
        activeStream = in;
        return chunkBytesRemaining != 0L;
    }

    private void setTotalLength(long total) {
        this.totalLength = total;
        if (cache != null && cacheKey != null && total > 0L) {
            cache.putTotalLength(cacheKey, total);
        }
    }

    private static void skipFully(InputStream in, long bytesToSkip) throws IOException {
        byte[] scratch = new byte[8192];
        long remaining = bytesToSkip;
        while (remaining > 0) {
            int n = in.read(scratch, 0, (int) Math.min(scratch.length, remaining));
            if (n == -1) {
                throw new EOFException("Unexpected EOF while skipping to " + bytesToSkip);
            }
            remaining -= n;
        }
    }

    private static void sleepBackoff(int retryIndex) throws IOException {
        long ms = retryIndex <= 1 ? 250L : (retryIndex == 2 ? 600L : 1200L);
        try {
            Thread.sleep(ms);
        } catch (InterruptedException ie) {
            Thread.currentThread().interrupt();
            throw new IOException("Interrupted during chunk retry backoff", ie);
        }
    }

    private void finishChunkQuietly() {
        activeCall = null;
        chunkAccum = null;
        activeChunkStart = -1L;
        if (activeStream != null) {
            try { activeStream.close(); } catch (Exception ignored) { }
            activeStream = null;
        }
        if (activeResponse != null) {
            try { activeResponse.close(); } catch (Exception ignored) { }
            activeResponse = null;
        }
        chunkBytesRemaining = C.LENGTH_UNSET;
    }

    private void abortChunkQuietly() {
        if (activeCall != null) {
            activeCall.cancel();
            activeCall = null;
        }
        finishChunkQuietly();
    }

    @Override public Uri getUri() {
        return uri;
    }

    @Override public Map<String, List<String>> getResponseHeaders() {
        return responseHeaders;
    }

    @Override public void close() {
        abortChunkQuietly();
        uri = null;
        dataSpec = null;
        cacheKey = null;
        responseHeaders = Collections.emptyMap();
        if (opened) {
            opened = false;
            transferEnded();
        }
    }

    // ---- Pure helpers (unit-tested in CoreTest) ----

    static long computeChunkEnd(long pos, long chunkBytes, long requestedEnd, long totalLength) {
        long end = pos + Math.max(1L, chunkBytes) - 1L;
        if (requestedEnd != C.LENGTH_UNSET) {
            end = Math.min(end, requestedEnd - 1L);
        }
        if (totalLength != C.LENGTH_UNSET && totalLength > 0L) {
            end = Math.min(end, totalLength - 1L);
        }
        return end;
    }

    static long parseClen(String uriStr) {
        if (uriStr == null) return C.LENGTH_UNSET;
        int q = uriStr.indexOf('?');
        if (q < 0) return C.LENGTH_UNSET;
        String query = uriStr.substring(q + 1);
        for (String pair : query.split("&")) {
            int eq = pair.indexOf('=');
            if (eq == 4 && pair.startsWith("clen")) {
                try {
                    long val = Long.parseLong(pair.substring(5));
                    if (val > 0L) return val;
                } catch (NumberFormatException ignored) { }
            }
        }
        return C.LENGTH_UNSET;
    }

    static long parseTotalFromContentRange(String header) {
        if (header == null) return C.LENGTH_UNSET;
        Matcher m = CONTENT_RANGE_PATTERN.matcher(header.trim());
        if (!m.matches()) return C.LENGTH_UNSET;
        String totalStr = m.group(3);
        if (totalStr == null || "*".equals(totalStr)) return C.LENGTH_UNSET;
        try {
            long val = Long.parseLong(totalStr);
            return val >= 0L ? val : C.LENGTH_UNSET;
        } catch (NumberFormatException ignored) {
            return C.LENGTH_UNSET;
        }
    }

    static long parseSpanFromContentRange(String header) {
        if (header == null) return C.LENGTH_UNSET;
        Matcher m = CONTENT_RANGE_PATTERN.matcher(header.trim());
        if (!m.matches()) return C.LENGTH_UNSET;
        String s = m.group(1), e = m.group(2);
        if (s == null || e == null) return C.LENGTH_UNSET;
        try {
            long start = Long.parseLong(s);
            long end = Long.parseLong(e);
            return end >= start ? (end - start + 1L) : C.LENGTH_UNSET;
        } catch (NumberFormatException ignored) {
            return C.LENGTH_UNSET;
        }
    }
}
