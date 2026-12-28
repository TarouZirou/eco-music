package dev.sapi.ecomusic;

import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Bounded, thread-safe in-memory byte-range cache for the currently playing track.
 *
 * <p>Scoped strictly to one active track key: switching tracks immediately releases the previous
 * track's chunks so heap usage stays bounded (default 12 MiB). Eliminates repeated network fetches
 * during A-B loops and seek scrubbing so looping back to point A completes in RAM without stalls.
 */
public final class TrackChunkCache {
    public static final long DEFAULT_MAX_BYTES = 12L * 1024L * 1024L;

    public static final class Slice {
        public final byte[] data;
        public final int offset;
        public final int length;

        Slice(byte[] data, int offset, int length) {
            this.data = data;
            this.offset = offset;
            this.length = length;
        }
    }

    private final long maxBytes;
    private final LinkedHashMap<Long, byte[]> chunks = new LinkedHashMap<>(32, 0.75f, true);
    private String activeKey = null;
    private long activeTotalLength = -1L;
    private long totalBytes = 0L;

    public TrackChunkCache() {
        this(DEFAULT_MAX_BYTES);
    }

    public TrackChunkCache(long maxBytes) {
        this.maxBytes = Math.max(64L * 1024L, maxBytes);
    }

    /** Looks up a cached chunk covering {@code byteOffset} for {@code trackKey}, or null on miss. */
    public synchronized Slice find(String trackKey, long byteOffset) {
        if (trackKey == null || !trackKey.equals(activeKey) || byteOffset < 0L || chunks.isEmpty()) {
            return null;
        }
        Long matchedStart = null;
        byte[] matchedData = null;
        for (Map.Entry<Long, byte[]> entry : chunks.entrySet()) {
            long start = entry.getKey();
            byte[] data = entry.getValue();
            if (byteOffset >= start && byteOffset < start + data.length) {
                matchedStart = start;
                matchedData = data;
                break;
            }
        }
        if (matchedStart == null) {
            return null;
        }
        // Touch for LRU ordering.
        chunks.get(matchedStart);
        int rel = (int) (byteOffset - matchedStart);
        return new Slice(matchedData, rel, matchedData.length - rel);
    }

    /** Stores a completed byte range for {@code trackKey}, evicting stale tracks or LRU chunks. */
    public synchronized void put(String trackKey, long startOffset, byte[] data) {
        if (trackKey == null || startOffset < 0L || data == null || data.length == 0) {
            return;
        }
        if (data.length > maxBytes) {
            return;
        }
        if (!trackKey.equals(activeKey)) {
            chunks.clear();
            totalBytes = 0L;
            activeTotalLength = -1L;
            activeKey = trackKey;
        }
        byte[] prev = chunks.put(startOffset, data);
        if (prev != null) {
            totalBytes -= prev.length;
        }
        totalBytes += data.length;
        evictIfNeeded();
    }

    public synchronized void putTotalLength(String trackKey, long totalLength) {
        if (trackKey == null || totalLength <= 0L) return;
        if (!trackKey.equals(activeKey)) {
            chunks.clear();
            totalBytes = 0L;
            activeKey = trackKey;
        }
        activeTotalLength = totalLength;
    }

    public synchronized long getTotalLength(String trackKey) {
        return (trackKey != null && trackKey.equals(activeKey)) ? activeTotalLength : -1L;
    }

    public synchronized void clear() {
        chunks.clear();
        totalBytes = 0L;
        activeTotalLength = -1L;
        activeKey = null;
    }

    public synchronized void clearIfMatches(String trackKey) {
        if (trackKey != null && trackKey.equals(activeKey)) {
            clear();
        }
    }

    public synchronized long sizeBytes() {
        return totalBytes;
    }

    private void evictIfNeeded() {
        if (totalBytes <= maxBytes) return;
        Iterator<Map.Entry<Long, byte[]>> it = chunks.entrySet().iterator();
        while (totalBytes > maxBytes && it.hasNext()) {
            Map.Entry<Long, byte[]> eldest = it.next();
            totalBytes -= eldest.getValue().length;
            it.remove();
        }
    }
}
