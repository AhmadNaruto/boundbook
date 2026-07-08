package io.github.libbbf

/**
 * Basic summary information extracted from a BBF file's metadata and footer.
 */
data class BbfSummary(
    val filePath: String,
    val pageCount: Long,
    val sectionCount: Long,
    val title: String?,
    val author: String?
)
