# `boundbook` — Rust implementation of the Bound Book Format

Follows the [Bound Book Format specification (v3)](https://github.com/ef1500/libbbf)

A pure Rust library for reading and writing **BBF** (Bound Book Format) archives — a compact binary
container optimised for sequential image/manga content. Designed to be fast, memory-efficient, and
Android-embeddable via JNI.

---

## Features

| Feature | Detail |
|---|---|
| **Memory-mapped reading** | `BbfReader` uses `memmap2` for zero-copy random access |
| **Fast building** | `BbfBuilder` with page-asset deduplication and string pooling |
| **Integrity checks** | Per-asset and whole-file `xxhash` verification |
| **Image processing** | Built-in resize + re-compress to JPEG / WebP / PNG via `image` + `mozjpeg` + `fast_image_resize` |
| **Section hierarchy** | Nested chapter/volume structure with parent references |
| **Multi-file helpers** | `BbfReader::summarize` and `scan_directory` for fast catalogue building without full file loads |
| **JNI binding** | Full `cdylib` target with `src/jni.rs` for Kotlin/Java on Android |

---

## Installation

```toml
[dependencies]
boundbook = "0.3.21"
```

For Android/JNI — compile as a dynamic library (`cdylib` is the default crate type):

```toml
[lib]
crate-type = ["cdylib"]
```

---

## Rust API

### Reading a BBF file

```rust
use boundbook::BbfReader;

fn main() -> boundbook::Result<()> {
    let reader = BbfReader::open("book.bbf")?;

    // Basic counts
    println!("Pages : {}", reader.page_count());
    println!("Assets: {}", reader.asset_count());

    // Iterate pages and assets
    let assets = reader.assets()?;
    let pages  = reader.pages()?;
    for (i, page) in pages.iter().enumerate() {
        println!("Page {}: asset #{}", i + 1, page.asset_idx);
    }

    // Read raw image bytes for one asset
    let data: &[u8] = reader.get_asset_data(&assets[0])?;

    // Verify integrity
    assert!(reader.verify_integrity()?);
    Ok(())
}
```

### Quick summary (no full file load)

```rust
use boundbook::BbfReader;

fn main() -> boundbook::Result<()> {
    // Single file — fast footer-only read
    let s = BbfReader::summarize("chapter1.bbf")?;
    println!("{:?} — {} pages", s.title, s.page_count);

    // Entire directory — parallel scan
    let chapters = BbfReader::scan_directory("/data/manga/")?;
    for c in &chapters {
        println!("{}: {} pages, {} sections", c.file_path, c.page_count, c.section_count);
    }
    Ok(())
}
```

### Writing a BBF file

```rust
use boundbook::BbfBuilder;

fn main() -> boundbook::Result<()> {
    let mut builder = BbfBuilder::with_defaults("output.bbf")?;

    builder.add_section("Chapter 1", 0, None);
    builder.add_page("cover.png", 0, 0)?;
    builder.add_page("page1.jpg", 1, 0)?;
    builder.add_metadata("title", "My Manga", None);
    builder.add_metadata("author", "Artist Name", Some("Chapter 1"));

    builder.finalize()?;
    Ok(())
}
```

### Writing with image processing

```rust
use boundbook::{BbfBuilder, ImageProcessingOptions, CompressionOptions, OutputFormat};

fn main() -> boundbook::Result<()> {
    let mut builder = BbfBuilder::with_defaults("output.bbf")?;

    let opts = ImageProcessingOptions {
        target_width: Some(1080),
        compression: Some(CompressionOptions {
            format: OutputFormat::Webp,
            quality: 90,
        }),
    };

    builder.add_page_processed("hires.png", 0, 0, &opts)?;
    builder.finalize()?;
    Ok(())
}
```

### Appending to an existing file

```rust
use boundbook::BbfBuilder;

fn main() -> boundbook::Result<()> {
    let mut builder = BbfBuilder::open_append("volume1.bbf")?;
    builder.add_section("Chapter 5", 40, None);
    builder.add_page("ch5_p1.jpg", 0, 0)?;
    builder.finalize()?;
    Ok(())
}
```

### One-shot directory pack

```rust
use boundbook::BbfBuilder;

fn main() -> boundbook::Result<()> {
    BbfBuilder::pack("/data/images/chapter1/", "chapter1.bbf")?;
    Ok(())
}
```

---

## Public API Reference

### `BbfReader`

| Method | Description |
|---|---|
| `open(path)` | Open a BBF file (memory-mapped) |
| `summarize(path)` | Parse footer only — returns `BbfSummary` without full mmap |
| `scan_directory(dir)` | Parallel scan of all `.bbf` files in a directory → `Vec<BbfSummary>` |
| `page_count()` | Number of logical pages |
| `asset_count()` | Number of unique assets |
| `pages()` | Slice of `PageEntry` structs |
| `assets()` | Slice of `AssetEntry` structs |
| `sections()` | Slice of `Section` structs |
| `metadata()` | Slice of `Metadata` structs |
| `get_asset_data(asset)` | Zero-copy byte slice for one asset |
| `get_string(offset)` | Resolve a string-pool offset to `&str` |
| `verify_integrity()` | Whole-file checksum verification |
| `verify_asset(index)` | Per-asset xxhash verification |
| `raw_data()` | Underlying mmap byte slice |

### `BbfSummary`

| Field | Type | Description |
|---|---|---|
| `file_path` | `String` | Absolute path to the `.bbf` file |
| `page_count` | `u64` | Number of pages |
| `section_count` | `u64` | Number of sections |
| `title` | `Option<String>` | Value of `"title"` metadata key, if present |
| `author` | `Option<String>` | Value of `"author"` metadata key, if present |

### `BbfBuilder`

| Method | Description |
|---|---|
| `new(path, guard_alignment, ream_threshold, flags)` | Full control constructor |
| `with_defaults(path)` | Recommended — sensible defaults |
| `open_append(path)` | Open existing file for appending |
| `pack(input_dir, output_path)` | One-shot directory → BBF conversion |
| `add_page(path, page_flags, asset_flags)` | Add page as-is |
| `add_page_processed(path, pf, af, options)` | Add page with resize/recompress |
| `add_page_bytes(data, pf, af)` | Add page from memory |
| `add_page_bytes_processed(data, pf, af, options)` | Add in-memory page with processing |
| `add_section(title, start_index, parent)` | Add logical chapter/volume |
| `add_metadata(key, value, parent)` | Add key-value metadata entry |
| `remove_section(title)` | Remove section and its assets |
| `finalize()` | Write all tables, hashes, and close the file |

### `OutputFormat`

`Jpeg` · `Webp` · `Png`

---

## JNI / Android Binding

See [`kotlin/README.md`](kotlin/README.md) for full setup, API reference, ProGuard/R8 rules,
and Kotlin usage examples.

---

## License

MIT

