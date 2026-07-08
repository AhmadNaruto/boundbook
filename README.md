# `boundbook` - A Rust implementation of the Bound Book specification

Follows the [Bound Book Format specification (v3)](https://github.com/ef1500/libbbf)

This crate provides a pure Rust implementation for reading and writing files in the Bound Book Format (BBF). It is designed to be fast, memory-efficient, and easily embeddable (including support for JNI bindings).

## Features

- **Efficient Reading**: Memmapped random access via `BbfReader` for reading assets, pages, and metadata without full file loading.
- **Fast Building**: Construct BBF books with `BbfBuilder`, featuring automatic page-asset deduplication, string pooling, and xxhash-based integrity checks.
- **Robust Verification**: Verify book integrity with checksum validation.

## Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
boundbook = "0.3.21"
```

If compiling for JNI (e.g., using it as a native library in Android/Kotlin/Java), compile with the dynamic library target (`cdylib`).

## Usage Examples

### Reading a BBF File

```rust
use boundbook::BbfReader;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Open the BBF file (memmapped internally)
    let reader = unsafe { BbfReader::open("book.BBF")? };

    // Get asset list
    let assets = reader.assets()?;
    println!("Total assets: {}", assets.len());

    // Iterate through pages
    let pages = reader.pages()?;
    for (i, page) in pages.iter().enumerate() {
        println!("Page {}: Asset index = {}", i + 1, page.asset_idx);
    }

    Ok(())
}
```

### Writing a BBF File

```rust
use boundbook::BbfBuilder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = BbfBuilder::with_defaults("output.BBF")?;

    // Add pages with their image data, indices, and page numbers
    builder.add_page("cover.png", 0, 0)?;
    builder.add_page("page1.png", 1, 1)?;

    // Finalize to write all headers, footer tables, and integrity hashes
    builder.finalize()?;
    Ok(())
}
```

## License

This project is licensed under the MIT License.
