# BBF Kotlin / JNI Binding

Full documentation for integrating the **boundbook** native library (`libio_github_libbbf.so`)
into an Android project via JNI.

---

## Table of Contents

1. [Project Structure](#1-project-structure)
2. [Setup — Building the Native Library](#2-setup--building-the-native-library)
3. [Setup — Android Project Integration](#3-setup--android-project-integration)
4. [ProGuard / R8 Rules](#4-proguardr8-rules)
5. [Kotlin API Reference](#5-kotlin-api-reference)
   - [BbfSummary](#bbfsummary)
   - [BbfMetadataEntry](#bbfmetadataentry)
   - [BbfReader](#bbfreader)
   - [BbfBuilder](#bbfbuilder)
   - [BbfOutputFormat](#bbfoutputformat)
6. [Usage Examples](#6-usage-examples)
7. [Error Handling](#7-error-handling)
8. [Threading](#8-threading)
9. [Memory Management](#9-memory-management)

---

## 1. Project Structure

```
kotlin/
├── README.md                          ← this file
└── io/github/libbbf/
    ├── BbfSummary.kt        data class – lightweight archive metadata
    ├── BbfMetadataEntry.kt  data class – one key/value metadata entry
    ├── BbfReader.kt         Closeable  – reads BBF archives
    └── BbfBuilder.kt        Closeable  – creates / appends BBF archives
```

The Kotlin sources are **thin wrappers** — every call goes through JNI into the Rust
`libio_github_libbbf.so` library. No Kotlin-side business logic or state duplication exists.

---

## 2. Setup — Building the Native Library

### Prerequisites

```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Install Android NDK targets
rustup target add aarch64-linux-android   # arm64-v8a  (required)
rustup target add armv7-linux-androideabi # armeabi-v7a (optional)
rustup target add x86_64-linux-android    # x86_64     (emulator)
rustup target add i686-linux-android      # x86        (old emulator)

# Install cargo-ndk (recommended build helper)
cargo install cargo-ndk
```

### Build

```bash
# Inside the boundbook directory:

# Build for all common Android ABIs
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ./jniLibs build --release

# Or manually per-ABI:
cargo build --release --target aarch64-linux-android
# .so is at: target/aarch64-linux-android/release/libio_github_libbbf.so
```

> **Tip:** Add a `build.gradle` task to run `cargo ndk` automatically before each build.

### Cargo.toml requirements

The crate must be built as a `cdylib`:

```toml
[lib]
crate-type = ["cdylib"]

[profile.release]
opt-level      = 3
lto            = true
codegen-units  = 1
panic          = "abort"   # shrinks binary, safe for Android
strip          = true      # remove debug symbols
```

---

## 3. Setup — Android Project Integration

### Step 1 — Copy the `.so` files

Place the compiled libraries in your Android module's `jniLibs` directory:

```
app/
└── src/
    └── main/
        ├── jniLibs/
        │   ├── arm64-v8a/
        │   │   └── libio_github_libbbf.so
        │   ├── armeabi-v7a/
        │   │   └── libio_github_libbbf.so
        │   └── x86_64/
        │       └── libio_github_libbbf.so
        └── ...
```

### Step 2 — Copy the Kotlin sources

Copy the four files from `kotlin/io/github/libbbf/` into your module's source set, e.g.:

```
app/src/main/java/io/github/libbbf/
├── BbfSummary.kt
├── BbfMetadataEntry.kt
├── BbfReader.kt
└── BbfBuilder.kt
```

### Step 3 — Verify `System.loadLibrary`

Both `BbfReader` and `BbfBuilder` companion objects already call:

```kotlin
System.loadLibrary("io_github_libbbf")
```

No additional setup is required.

### Step 4 — Gradle (optional packaging control)

```groovy
android {
    defaultConfig {
        ndk {
            // include only the ABIs you ship
            abiFilters "arm64-v8a", "armeabi-v7a"
        }
    }
}
```

---

## 4. ProGuard / R8 Rules

Because the JNI methods are called from the **native side** (Rust → JVM), R8 cannot see the
call sites and will strip or rename these classes unless you protect them explicitly.

Add the following to your `proguard-rules.pro`:

```proguard
# ─────────────────────────────────────────────────────────────────────────────
# boundbook JNI binding — keep all classes called from native code
# ─────────────────────────────────────────────────────────────────────────────

# Keep the data classes constructed by Rust via env.new_object()
-keep class io.github.libbbf.BbfSummary { *; }
-keep class io.github.libbbf.BbfMetadataEntry { *; }

# Keep BbfReader and BbfBuilder: constructors are called from native,
# and all public/external methods are JNI entry points
-keep class io.github.libbbf.BbfReader {
    public <init>(long);
    public static native io.github.libbbf.BbfReader open(java.lang.String);
    public static native io.github.libbbf.BbfSummary summarize(java.lang.String);
    public static native io.github.libbbf.BbfSummary[] scanDirectory(java.lang.String);
    private native long pageCount(long);
    private native long assetCount(long);
    private native boolean verifyIntegrity(long);
    private native boolean verifyAsset(long, long);
    private native byte[] getAssetData(long, long);
    private native io.github.libbbf.BbfMetadataEntry[] getMetadata(long);
    private native void freeReader(long);
}

-keep class io.github.libbbf.BbfBuilder {
    public <init>(long);
    public static native io.github.libbbf.BbfBuilder withDefaults(java.lang.String);
    public static native io.github.libbbf.BbfBuilder openAppend(java.lang.String);
    public static native void pack(java.lang.String, java.lang.String);
    private native void addPage(long, java.lang.String, int, int);
    private native void addPageProcessed(long, java.lang.String, int, int, java.lang.Integer, java.lang.String, int);
    private native void addSection(long, java.lang.String, int, java.lang.String);
    private native void addMetadata(long, java.lang.String, java.lang.String, java.lang.String);
    private native boolean removeSection(long, java.lang.String);
    private native void finalizeBuilder(long);
    private native void freeBuilder(long);
}

# Keep the OutputFormat enum used by BbfBuilder
-keep enum io.github.libbbf.BbfOutputFormat { *; }

# Prevent obfuscation of the package (optional but safe)
-keeppackagenames io.github.libbbf
```

> **Important:** If you use `minifyEnabled true` in any build variant (including release), these
> rules **must** be present or the app will crash at runtime with `NoSuchMethodError` or
> `ClassNotFoundException`.

---

## 5. Kotlin API Reference

### `BbfSummary`

```kotlin
data class BbfSummary(
    val filePath: String,       // absolute path of the source .bbf file
    val pageCount: Long,        // number of logical pages
    val sectionCount: Long,     // number of sections (chapters/volumes)
    val title: String?,         // value of the "title" metadata key, or null
    val author: String?,        // value of the "author" metadata key, or null
)
```

Returned by `BbfReader.summarize()` and `BbfReader.scanDirectory()`. Reading a summary **does
not** keep the file open — it is a one-shot footer parse.

---

### `BbfMetadataEntry`

```kotlin
data class BbfMetadataEntry(
    val key: String,            // metadata key
    val value: String,          // metadata value
    val parentTitle: String?,   // section this entry belongs to, or null (global)
)
```

---

### `BbfReader`

Implements `Closeable`. Always use `use {}` or call `close()` explicitly.

#### Factory functions (companion object)

| Function | Returns | Description |
|---|---|---|
| `open(path: String)` | `BbfReader` | Open a BBF file with full memory-mapped access |
| `summarize(path: String)` | `BbfSummary` | Parse footer only — very fast, no mmap |
| `scanDirectory(dirPath: String)` | `Array<BbfSummary>` | Parallel scan of all `.bbf` files in a directory |

All factory functions throw `IOException` on error.

#### Instance properties

| Property | Type | Description |
|---|---|---|
| `pageCount` | `Long` | Number of logical pages in the archive |
| `assetCount` | `Long` | Number of unique image assets |

#### Instance methods

| Method | Returns | Throws | Description |
|---|---|---|---|
| `verifyIntegrity()` | `Boolean` | `IOException` | Full file xxhash verification |
| `verifyAsset(index: Long)` | `Boolean` | `IOException` | Single asset checksum check |
| `getAssetData(index: Long)` | `ByteArray` | `IOException` | Raw image bytes for one asset |
| `getMetadata()` | `Array<BbfMetadataEntry>` | `IOException` | All metadata entries |
| `close()` | `Unit` | — | Free native handle |

---

### `BbfBuilder`

Implements `Closeable`. Call `finalize()` to **write** the archive; calling only `close()`
without `finalize()` **discards** the output.

#### Factory functions (companion object)

| Function | Returns | Description |
|---|---|---|
| `withDefaults(path: String)` | `BbfBuilder` | New file with default settings |
| `openAppend(path: String)` | `BbfBuilder` | Open existing file for appending |
| `pack(inputPath: String, outputPath: String)` | `Unit` | Directory → BBF in one call |

All factory functions throw `IOException` on error.

#### Instance methods

| Method | Returns | Throws | Description |
|---|---|---|---|
| `addPage(imagePath, pageFlags, assetFlags)` | `Unit` | `IOException` | Add image page as-is |
| `addPageProcessed(imagePath, pageFlags, assetFlags, targetWidth?, compressionFormat?, compressionQuality)` | `Unit` | `IOException` | Add with optional resize + recompress |
| `addSection(title, flags, parentTitle?)` | `Unit` | — | Add chapter / volume section |
| `addMetadata(key, value, parentTitle?)` | `Unit` | — | Add key-value metadata |
| `removeSection(title)` | `Boolean` | `IOException` | Remove section (true if found) |
| `finalize()` | `Unit` | `IOException` | Write file to disk, free handle |
| `close()` | `Unit` | — | Discard without writing |

---

### `BbfOutputFormat`

```kotlin
enum class BbfOutputFormat(internal val value: String) {
    JPEG("jpeg"),
    WEBP("webp"),
    PNG("png"),
}
```

Used with `addPageProcessed()`. PNG ignores the `compressionQuality` parameter.

---

## 6. Usage Examples

### Read a single file

```kotlin
import io.github.libbbf.BbfReader

BbfReader.open("/data/user/0/com.example.app/files/chapter1.bbf").use { reader ->
    println("Pages : ${reader.pageCount}")
    println("Assets: ${reader.assetCount}")

    // Verify file integrity before reading
    if (!reader.verifyIntegrity()) {
        error("Corrupt archive!")
    }

    // Load the first page image as raw bytes (e.g., for BitmapFactory)
    val bytes: ByteArray = reader.getAssetData(0)
    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)

    // Read all metadata
    reader.getMetadata().forEach { meta ->
        println("[${meta.parentTitle ?: "global"}] ${meta.key} = ${meta.value}")
    }
}
```

---

### Get a quick summary (no file kept open)

```kotlin
import io.github.libbbf.BbfReader
import io.github.libbbf.BbfSummary

val summary: BbfSummary = BbfReader.summarize("/data/manga/chapter1.bbf")
println("Title  : ${summary.title ?: "untitled"}")
println("Author : ${summary.author ?: "unknown"}")
println("Pages  : ${summary.pageCount}")
println("Sections: ${summary.sectionCount}")
```

---

### Scan a directory (multi-chapter / per-chapter layout)

```kotlin
import io.github.libbbf.BbfReader

// Scan runs in parallel on the Rust side — fast even with hundreds of files
val chapters = BbfReader.scanDirectory("/data/manga/one_piece/")
    .sortedBy { it.filePath }

chapters.forEachIndexed { i, s ->
    println("Chapter ${i + 1}: ${s.filePath}")
    println("  pages=${s.pageCount}  sections=${s.sectionCount}")
    println("  title=${s.title}")
}
```

---

### Build a new archive

```kotlin
import io.github.libbbf.BbfBuilder

BbfBuilder.withDefaults("/sdcard/output/manga.bbf").use { builder ->
    // Add a top-level section (chapter)
    builder.addSection("Chapter 1", flags = 0)

    // Add global metadata
    builder.addMetadata("title", "My Manga")
    builder.addMetadata("author", "Artist Name")
    builder.addMetadata("language", "en")

    // Add chapter-scoped metadata
    builder.addMetadata("subtitle", "The Beginning", parentTitle = "Chapter 1")

    // Add pages
    builder.addPage("/data/images/cover.jpg")
    builder.addPage("/data/images/p001.jpg")
    builder.addPage("/data/images/p002.jpg")

    builder.finalize()   // writes and closes — mandatory
}
```

---

### Build with image processing (resize + recompress)

```kotlin
import io.github.libbbf.BbfBuilder
import io.github.libbbf.BbfOutputFormat

BbfBuilder.withDefaults("/sdcard/output/manga_compressed.bbf").use { builder ->
    builder.addSection("Chapter 1")

    // Resize to 1080 px wide, convert to WebP at quality 90
    builder.addPageProcessed(
        imagePath          = "/data/images/hires_001.png",
        targetWidth        = 1080,
        compressionFormat  = BbfOutputFormat.WEBP,
        compressionQuality = 90,
    )

    // JPEG re-encode, no resize
    builder.addPageProcessed(
        imagePath          = "/data/images/p002.png",
        compressionFormat  = BbfOutputFormat.JPEG,
        compressionQuality = 85,
    )

    // Add as-is (no processing)
    builder.addPage("/data/images/p003.webp")

    builder.finalize()
}
```

---

### Append pages to an existing archive

```kotlin
import io.github.libbbf.BbfBuilder

BbfBuilder.openAppend("/sdcard/manga/volume1.bbf").use { builder ->
    builder.addSection("Chapter 5", parentTitle = null)
    builder.addPage("/data/images/ch5_p001.jpg")
    builder.addPage("/data/images/ch5_p002.jpg")
    builder.addMetadata("subtitle", "New Horizons", parentTitle = "Chapter 5")
    builder.finalize()
}
```

---

### One-shot directory pack

```kotlin
import io.github.libbbf.BbfBuilder

// Packs all images from a directory into a single BBF file
BbfBuilder.pack(
    inputPath  = "/data/images/chapter1/",
    outputPath = "/sdcard/output/chapter1.bbf",
)
```

---

### Remove a section

```kotlin
import io.github.libbbf.BbfBuilder

BbfBuilder.openAppend("/sdcard/manga/volume1.bbf").use { builder ->
    val removed = builder.removeSection("Chapter 3")
    println("Section removed: $removed")
    builder.finalize()
}
```

---

### Build a library catalogue from multiple BBF files

```kotlin
import io.github.libbbf.BbfReader
import io.github.libbbf.BbfSummary

data class LibraryEntry(
    val path: String,
    val title: String,
    val author: String,
    val pages: Long,
    val chapters: Long,
)

fun buildCatalogue(libraryDir: String): List<LibraryEntry> =
    BbfReader.scanDirectory(libraryDir)
        .sortedBy { it.filePath }
        .map { s ->
            LibraryEntry(
                path     = s.filePath,
                title    = s.title   ?: s.filePath.substringAfterLast('/'),
                author   = s.author  ?: "Unknown",
                pages    = s.pageCount,
                chapters = s.sectionCount,
            )
        }
```

---

## 7. Error Handling

All JNI functions that can fail throw `java.io.IOException`. Wrap calls accordingly:

```kotlin
try {
    BbfReader.open(path).use { reader ->
        // ...
    }
} catch (e: IOException) {
    Log.e("BBF", "Failed to open archive: ${e.message}")
}
```

For coroutines, run on an IO dispatcher:

```kotlin
val reader = withContext(Dispatchers.IO) {
    BbfReader.open(path)
}
// Remember to close on the same dispatcher
withContext(Dispatchers.IO) { reader.close() }

// Or:
withContext(Dispatchers.IO) {
    BbfReader.open(path).use { reader ->
        reader.getAssetData(0)
    }
}
```

---

## 8. Threading

- The Rust library uses **`rayon`** internally for `scan_directory` (parallel file parsing).
- `BbfReader` instances are **not** thread-safe. Do not share a single instance across threads.
- `BbfBuilder` instances are **not** thread-safe. Use one builder per thread/coroutine.
- Native memory is owned by the Rust side; the JVM handle (a `Long`) is not protected by the GC.
  Always ensure `close()` / `finalize()` is called via `use {}` or `try/finally`.

---

## 9. Memory Management

| Scenario | Action |
|---|---|
| Normal read | Use `BbfReader.open(...).use { }` — `close()` frees the mmap |
| Normal write | Use `BbfBuilder.withDefaults(...).use { ... builder.finalize() }` |
| Finalize called | The native `Box<BbfBuilder>` is consumed; handle is zeroed in Kotlin |
| Close without finalize | `freeBuilder` drops the Rust struct; output file is **not** written |
| Library not found | `UnsatisfiedLinkError` at class-load time — check `.so` placement and ABI |

The `nativeHandle: Long` stored in each Kotlin object is a raw `*mut T` pointer cast to `jlong`.
After `close()` or `finalize()`, the handle is set to `0L` and no further native calls are made.
