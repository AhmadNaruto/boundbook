package io.github.libbbf

import java.io.Closeable
import java.io.IOException

/**
 * Output format for compressed images.
 */
enum class BbfOutputFormat(internal val value: String) {
    JPEG("jpeg"),
    WEBP("webp"),
    PNG("png"),
}

/**
 * Builds and writes BBF archive files.
 *
 * Use [withDefaults] or [openAppend] to create an instance, or [pack] for a
 * one-shot directory conversion. Always call [finalize] **or** [close] when
 * done. Calling [finalize] writes and closes the archive; [close] without
 * [finalize] discards any uncommitted data.
 *
 * Example:
 * ```kotlin
 * BbfBuilder.withDefaults("/path/to/output.bbf").use { builder ->
 *     builder.addSection("Chapter 1")
 *     builder.addPage("/path/to/page1.jpg")
 *     builder.addMetadata("title", "My Manga")
 *     builder.finalize()
 * }
 * ```
 */
class BbfBuilder private constructor(private var nativeHandle: Long) : Closeable {

    // ──────────────────────────────────────────────────────────────────────
    // Page operations
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Adds a page to the archive from [imagePath] with no processing.
     *
     * @param imagePath Absolute path to the source image file.
     * @param pageFlags Bitmask of page-level flags (default 0).
     * @param assetFlags Bitmask of asset-level flags (default 0).
     * @throws IOException on native error.
     */
    @Throws(IOException::class)
    fun addPage(
        imagePath: String,
        pageFlags: Int = 0,
        assetFlags: Int = 0,
    ) = addPage(nativeHandle, imagePath, pageFlags, assetFlags)

    /**
     * Adds a page with optional resize and recompression.
     *
     * @param imagePath Absolute path to the source image file.
     * @param pageFlags Bitmask of page-level flags (default 0).
     * @param assetFlags Bitmask of asset-level flags (default 0).
     * @param targetWidth Optional width to resize the image to (maintains aspect ratio).
     * @param compressionFormat Target format ([BbfOutputFormat]) or null to keep original.
     * @param compressionQuality JPEG/WebP quality (0–100). Ignored for PNG.
     * @throws IOException on native error.
     */
    @Throws(IOException::class)
    fun addPageProcessed(
        imagePath: String,
        pageFlags: Int = 0,
        assetFlags: Int = 0,
        targetWidth: Int? = null,
        compressionFormat: BbfOutputFormat? = null,
        compressionQuality: Int = 85,
    ) = addPageProcessed(
        nativeHandle,
        imagePath,
        pageFlags,
        assetFlags,
        targetWidth,
        compressionFormat?.value,
        compressionQuality,
    )

    // ──────────────────────────────────────────────────────────────────────
    // Section / metadata operations
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Adds a logical section (e.g. a chapter) to the archive.
     *
     * @param title Unique section title.
     * @param flags Bitmask of section-level flags (default 0).
     * @param parentTitle Parent section title for nested structures, or null for root.
     */
    fun addSection(
        title: String,
        flags: Int = 0,
        parentTitle: String? = null,
    ) = addSection(nativeHandle, title, flags, parentTitle ?: "")

    /**
     * Adds a key/value metadata entry.
     *
     * @param key Metadata key.
     * @param value Metadata value.
     * @param parentTitle Section title to scope this entry to, or null for global.
     */
    fun addMetadata(
        key: String,
        value: String,
        parentTitle: String? = null,
    ) = addMetadata(nativeHandle, key, value, parentTitle ?: "")

    /**
     * Removes the section with [title] and all its associated pages/metadata.
     *
     * @return true if the section was found and removed, false otherwise.
     * @throws IOException on native error.
     */
    @Throws(IOException::class)
    fun removeSection(title: String): Boolean = removeSection(nativeHandle, title)

    // ──────────────────────────────────────────────────────────────────────
    // Lifecycle
    // ──────────────────────────────────────────────────────────────────────

    /**
     * Finalizes and writes the archive to disk.
     * After calling this the native handle is consumed; do not use the builder again.
     *
     * @throws IOException if writing fails.
     */
    @Throws(IOException::class)
    fun finalize() {
        if (nativeHandle != 0L) {
            finalizeBuilder(nativeHandle)
            nativeHandle = 0L // handle consumed by Rust Box::from_raw
        }
    }

    /**
     * Releases the native builder without writing data.
     * If you want to save the archive, call [finalize] instead.
     */
    override fun close() {
        if (nativeHandle != 0L) {
            freeBuilder(nativeHandle)
            nativeHandle = 0L
        }
    }

    // ──────────────────────────────────────────────────────────────────────
    // Native bindings (private, instance)
    // ──────────────────────────────────────────────────────────────────────

    private external fun addPage(
        handle: Long,
        imagePath: String,
        pageFlags: Int,
        assetFlags: Int,
    )

    private external fun addPageProcessed(
        handle: Long,
        imagePath: String,
        pageFlags: Int,
        assetFlags: Int,
        targetWidth: Int?,
        compressionFormat: String?,
        compressionQuality: Int,
    )

    private external fun addSection(
        handle: Long,
        title: String,
        flags: Int,
        parentTitle: String,
    )

    private external fun addMetadata(
        handle: Long,
        key: String,
        value: String,
        parentTitle: String,
    )

    private external fun removeSection(handle: Long, title: String): Boolean

    private external fun finalizeBuilder(handle: Long)

    private external fun freeBuilder(handle: Long)

    // ──────────────────────────────────────────────────────────────────────
    // Companion (factory functions)
    // ──────────────────────────────────────────────────────────────────────

    companion object {
        init {
            System.loadLibrary("io_github_libbbf")
        }

        /**
         * Creates a new BBF file at [path] with default compression/format settings.
         *
         * @param path Absolute path for the output `.bbf` file.
         * @throws IOException if the file cannot be created.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun withDefaults(path: String): BbfBuilder

        /**
         * Opens an existing BBF file at [path] for appending additional pages or metadata.
         *
         * @param path Absolute path to an existing `.bbf` file.
         * @throws IOException if the file cannot be opened.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun openAppend(path: String): BbfBuilder

        /**
         * Converts an entire image directory into a BBF archive in one call.
         *
         * @param inputPath Directory containing source images.
         * @param outputPath Destination `.bbf` file path.
         * @throws IOException on conversion error.
         */
        @JvmStatic
        @Throws(IOException::class)
        external fun pack(inputPath: String, outputPath: String)
    }
}
