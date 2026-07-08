package io.github.libbbf

import java.io.Closeable
import java.io.IOException

/**
 * Reads BBF archive files.
 *
 * Use [open] or [summarize] factory functions to create an instance.
 * Always call [close] (or use `use {}`) when done to release the native handle.
 *
 * Example:
 * ```kotlin
 * BbfReader.open("/path/to/file.bbf").use { reader ->
 *     val pageCount = reader.pageCount
 *     val bytes     = reader.getAssetData(0)
 * }
 * ```
 */
class BbfReader private constructor(private var nativeHandle: Long) : Closeable {

    // ──────────────────────────────────────────────────────────────────────
    // Properties
    // ──────────────────────────────────────────────────────────────────────

    /** Total number of image/asset pages in the archive. */
    val pageCount: Long
        get() = pageCount(nativeHandle)

    /** Total number of raw assets embedded in the archive. */
    val assetCount: Long
        get() = assetCount(nativeHandle)

    // ──────────────────────────────────────────────────────────────────────
    // Verification
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Verifies the overall integrity of the archive (footer + all checksums).
     * @throws IOException if the native handle is invalid.
     */
    @Throws(IOException::class)
    fun verifyIntegrity(): Boolean = verifyIntegrity(nativeHandle)

    /**
     * Verifies a single asset's checksum at the given index.
     * @throws IOException if the index is out of bounds or the handle is invalid.
     */
    @Throws(IOException::class)
    fun verifyAsset(index: Long): Boolean = verifyAsset(nativeHandle, index)

    // ──────────────────────────────────────────────────────────────────────
    // Data access
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Returns the raw byte content of the asset at [index].
     * @throws IOException on native error or out-of-bounds index.
     */
    @Throws(IOException::class)
    fun getAssetData(index: Long): ByteArray = getAssetData(nativeHandle, index)

    /**
     * Returns all metadata entries embedded in the archive.
     * @throws IOException on native error.
     */
    @Throws(IOException::class)
    fun getMetadata(): Array<BbfMetadataEntry> = getMetadata(nativeHandle)

    // ──────────────────────────────────────────────────────────────────────
    // Lifecycle
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Closes the reader and frees the native memory.
     * Calling any method after [close] results in undefined behaviour.
     */
    override fun close() {
        if (nativeHandle != 0L) {
            freeReader(nativeHandle)
            nativeHandle = 0L
        }
    }

    // ──────────────────────────────────────────────────────────────────────
    // Native bindings (private, instance)
    // ──────────────────────────────────────────────────────────────────────

    private external fun pageCount(handle: Long): Long
    private external fun assetCount(handle: Long): Long
    private external fun verifyIntegrity(handle: Long): Boolean
    private external fun verifyAsset(handle: Long, index: Long): Boolean
    private external fun getAssetData(handle: Long, index: Long): ByteArray
    private external fun getMetadata(handle: Long): Array<BbfMetadataEntry>
    private external fun freeReader(handle: Long)

    // ──────────────────────────────────────────────────────────────────────
    // Companion (factory + static helpers)
    // ──────────────────────────────────────────────────────────────────────

    companion object {
        init {
            System.loadLibrary("io_github_libbbf")
        }

        /**
         * Opens a BBF file and returns a [BbfReader] instance.
         *
         * @param path Absolute path to the `.bbf` file.
         * @throws IOException if the file cannot be opened or is corrupt.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun open(path: String): BbfReader

        /**
         * Returns lightweight summary metadata for a single BBF file without
         * keeping it open. Ideal for building catalogue lists quickly.
         *
         * @param path Absolute path to the `.bbf` file.
         * @throws IOException if the file cannot be read.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun summarize(path: String): BbfSummary

        /**
         * Scans a directory for all `.bbf` files and returns a [BbfSummary]
         * for each without opening any file fully. Useful for multi-file
         * (per-chapter) layouts.
         *
         * @param dirPath Absolute path to a directory containing `.bbf` files.
         * @throws IOException if the directory cannot be read.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun scanDirectory(dirPath: String): Array<BbfSummary>
    }
}
