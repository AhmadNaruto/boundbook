package io.github.libbbf

/**
 * Represents a single metadata key/value entry from a BBF file.
 *
 * @param key The metadata key string.
 * @param value The metadata value string.
 * @param parentTitle The section title this entry belongs to, or null for global metadata.
 */
data class BbfMetadataEntry(
    val key: String,
    val value: String,
    val parentTitle: String?
)
