# BBF Kotlin / JNI Binding

Folder ini berisi wrapper Kotlin untuk native library **boundbook** (`libio_github_libbbf.so`).

## Struktur

```
kotlin/
└── io/github/libbbf/
    ├── BbfSummary.kt        – Data class ringkasan metadata file BBF
    ├── BbfMetadataEntry.kt  – Data class untuk satu entri metadata key/value
    ├── BbfReader.kt         – Membaca file BBF (implements Closeable)
    └── BbfBuilder.kt        – Membuat / mengubah file BBF (implements Closeable)
```

## Cara Menggunakan

### Membaca satu file

```kotlin
BbfReader.open("/data/manga/chapter1.bbf").use { reader ->
    println("Total halaman: ${reader.pageCount}")

    val bytes = reader.getAssetData(0)          // halaman pertama
    val ok    = reader.verifyIntegrity()
    val meta  = reader.getMetadata()
}
```

### Ringkasan cepat (tanpa buka file penuh)

```kotlin
val summary: BbfSummary = BbfReader.summarize("/data/manga/chapter1.bbf")
println("${summary.title} – ${summary.pageCount} halaman")
```

### Scan direktori (multi-chapter)

```kotlin
val chapters: Array<BbfSummary> = BbfReader.scanDirectory("/data/manga/")
chapters.sortedBy { it.filePath }.forEach { s ->
    println("${s.filePath}: ${s.pageCount} hal, ${s.sectionCount} section")
}
```

### Menulis file baru

```kotlin
BbfBuilder.withDefaults("/data/output/manga.bbf").use { builder ->
    builder.addSection("Chapter 1")
    builder.addPage("/data/images/p001.jpg")
    builder.addPage("/data/images/p002.jpg")
    builder.addMetadata("title", "Judul Manga", parentTitle = "Chapter 1")
    builder.finalize()   // tulis ke disk
}
```

### Tulis dengan kompresi / resize

```kotlin
BbfBuilder.withDefaults("/data/output/manga.bbf").use { builder ->
    builder.addPageProcessed(
        imagePath         = "/data/images/p001.png",
        targetWidth       = 1080,
        compressionFormat = BbfOutputFormat.WEBP,
        compressionQuality = 90,
    )
    builder.finalize()
}
```

### Append ke file yang sudah ada

```kotlin
BbfBuilder.openAppend("/data/manga/chapter1.bbf").use { builder ->
    builder.addSection("Chapter 2")
    builder.addPage("/data/images/c2p001.jpg")
    builder.finalize()
}
```

### Pack direktori sekaligus

```kotlin
BbfBuilder.pack(
    inputPath  = "/data/images/chapter1/",
    outputPath = "/data/output/chapter1.bbf",
)
```

## Native Library

Library harus dikompil dengan `cargo build --release` dan `.so` ditempatkan di
`jniLibs/<abi>/libio_github_libbbf.so` pada proyek Android.

```
cargo build --release --target aarch64-linux-android
```
