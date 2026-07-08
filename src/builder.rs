use {
    crate::prelude::*,
    hashbrown::{HashMap, HashSet},
    image::GenericImageView,
    std::{
        fs::{File, OpenOptions},
        io::{BufWriter, Seek, Write},
        path::Path,
    },
    xxhash_rust::xxh3::{Xxh3, xxh3_128},
};

/// Target output image format for compression
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// JPEG format (compressed with MozJPEG)
    Jpeg,
    /// WebP format (compressed with LibWebP)
    Webp,
    /// PNG format (compressed with default PNG encoder)
    Png,
}

/// Options for compressing resized assets
#[derive(Debug, Clone, Copy)]
pub struct CompressionOptions {
    /// Format to compress the asset to
    pub format: OutputFormat,
    /// Compression quality from 1 to 100
    pub quality: u8,
}

/// Configuration options for resizing and compressing pages before they are stored in the BBF file
#[derive(Debug, Clone, Copy)]
pub struct ImageProcessingOptions {
    /// Target width in pixels. If Some, the image will be scaled proportionally.
    pub target_width: Option<u32>,
    /// Compression settings. If None, original format and quality are preserved.
    pub compression: Option<CompressionOptions>,
}

/// a BBF file builder
///
/// provides methods for making a bound book format (BBF) file with assets, pages, sections, and
/// metadata. this builder handles deduplication of assets, string pooling, alignment, and integrity
/// hashing.
pub struct BbfBuilder {
    /// buffered writer for the output file
    writer: BufWriter<File>,
    /// current byte offset in the output file
    current_offset: u64,
    /// collection of asset entries (deduped image data)
    assets: Vec<AssetEntry>,
    /// collection of page entries (refs to assets)
    pages: Vec<PageEntry>,
    /// collection of section entries (chapter/section organization)
    sections: Vec<Section>,
    /// collection of metadata k-v pairs
    metadata: Vec<Metadata>,
    /// pooled null-terminated strings for efficient storage
    string_pool: Vec<u8>,
    /// maps asset hashes to their indices for deduplication
    dedupe_map: HashMap<u128, u64>,
    /// maps strings to their offsets in the string pool
    string_map: HashMap<String, u64>,
    /// alignment exponent for guard alignment (actual bytes = 1 << guard_value)
    guard_value: u8,
    /// ream size exponent for small asset threshold (actual bytes = 1 << ream_value)
    ream_value: u8,
    /// flags for header config
    header_flags: u32,
}

impl BbfBuilder {
    /// makes a new BBF builder with custom alignment and ream size
    ///
    /// initializes a new BBF file at the specified path and writes the header. validates that
    /// alignment and ream size exponents are within acceptable bounds. prompts user for
    /// confirmation if alignment exponent exceeds 16 to prevent excessive fragmentation.
    ///
    /// # Arguments
    ///
    /// * `output_path` - path where the BBF file will be made
    /// * `alignment` - alignment exp for asset data (actual alignment = 1 << alignment bytes)
    /// * `ream_size` - ream size exp for small asset threshold (actual size = 1 << ream_size bytes)
    /// * `flags` - header flags for config opts
    ///
    /// # Returns
    ///
    /// a new [`BbfBuilder`] instance ready to accept assets, pages, sections, and metadata
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - user declines the confirmation prompt for alignment > 16
    /// - alignment exponent exceeds 16 (64kb) without user confirmation
    /// - ream size exponent exceeds 16 (64kb)
    /// - file creation fails
    /// - writing the initial header fails
    pub fn new<P: AsRef<Path>>(
        output_path: P,
        alignment: u8,
        ream_size: u8,
        flags: u32,
    ) -> Result<Self> {
        if alignment > 16 {
            return Err(BbfError::Other {
                message: "Alignment exponent must not exceed 16 (64KB). This creates excessive fragmentation.".into()
            });
        }

        if ream_size > 16 {
            return Err(BbfError::Other {
                message: "Ream size exponent must not exceed 16 (64KB)".into(),
            });
        }

        let file = File::create(output_path)?;
        let mut writer = BufWriter::new(file);

        let header = BbfHeader {
            magic: *MAGIC,
            version: VERSION,
            header_len: std::mem::size_of::<BbfHeader>() as u16,
            flags: 0,
            alignment: 0,
            ream_size: 0,
            reserved_extra: 0,
            footer_offset: 0,
            reserved: [0; 40],
        };

        Self::write_struct(&mut writer, &header)?;
        let current_offset = std::mem::size_of::<BbfHeader>() as u64;

        Ok(Self {
            writer,
            current_offset,
            assets: Vec::new(),
            pages: Vec::new(),
            sections: Vec::new(),
            metadata: Vec::new(),
            string_pool: Vec::new(),
            dedupe_map: HashMap::new(),
            string_map: HashMap::new(),
            guard_value: alignment,
            ream_value: ream_size,
            header_flags: flags,
        })
    }

    /// creates a new BBF builder with default settings
    ///
    /// initializes a builder with standard alignment (12, or 4kb) and ream size (16, or 64kb), and
    /// enables variable ream size flag for optimizing small assets
    ///
    /// # Arguments
    ///
    /// * `output_path` - path where the BBF file will be created
    ///
    /// # Returns
    ///
    /// a new `BbfBuilder` instance configured with default values
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - file creation fails
    /// - writing the initial header fails
    pub fn with_defaults<P: AsRef<Path>>(output_path: P) -> Result<Self> {
        Self::new(
            output_path,
            DEFAULT_GUARD_ALIGNMENT,
            DEFAULT_SMALL_REAM_THRESHOLD,
            BBF_VARIABLE_REAM_SIZE_FLAG,
        )
    }

    /// opens an existing BBF file in append mode
    ///
    /// loads all existing assets, pages, sections, metadata, and string pool entries into the
    /// builder state. seeks to the start of the index region so that newly added assets will
    /// overwrite the old index region, eliminating any empty padding/dead space.
    ///
    /// # Arguments
    ///
    /// * `path` - path to the existing BBF file
    ///
    /// # Returns
    ///
    /// a new [`BbfBuilder`] instance primed with the existing content, ready to accept updates
    ///
    /// # Errors
    ///
    /// returns an error if the file cannot be read, validated, or opened in read-write mode
    pub fn open_append<P: AsRef<Path>>(path: P) -> Result<Self> {
        let reader = BbfReader::open(&path)?;

        let header = *reader.header();
        let footer = *reader.footer();

        let existing_assets = reader.assets()?.to_vec();
        let existing_pages = reader.pages()?.to_vec();
        let existing_sections = reader.sections()?.to_vec();
        let existing_metadata = reader.metadata()?.to_vec();

        let mut string_pool = Vec::new();
        let mut string_map = HashMap::new();

        let pool_start = footer.string_pool_offset as usize;
        let pool_size = footer.string_pool_size as usize;
        if pool_size > 0 {
            let raw_data = reader.raw_data();
            let pool_end = pool_start
                .checked_add(pool_size)
                .ok_or_else(|| BbfError::Other {
                    message: "String pool end offset overflow".into(),
                })?;

            if pool_end <= raw_data.len() {
                let pool_data = &raw_data[pool_start..pool_end];
                string_pool = pool_data.to_vec();

                let mut offset = 0;
                while offset < pool_data.len() {
                    if let Some(null_pos) = pool_data[offset..].iter().position(|&b| b == 0) {
                        let end_offset = offset.checked_add(null_pos).ok_or_else(|| {
                            BbfError::IntegerOverflow {
                                description: "string pool entry parsing overflow".into(),
                            }
                        })?;
                        let s_bytes = &pool_data[offset..end_offset];
                        if let Ok(s) = std::str::from_utf8(s_bytes) {
                            string_map.insert(s.to_string(), offset as u64);
                        }
                        offset =
                            end_offset
                                .checked_add(1)
                                .ok_or_else(|| BbfError::IntegerOverflow {
                                    description: "string pool parsing offset overflow".into(),
                                })?;
                    } else {
                        break;
                    }
                }
            }
        }

        let mut dedupe_map = HashMap::new();
        for (idx, asset) in existing_assets.iter().enumerate() {
            let hash128 = (asset.asset_hash[0] as u128) | ((asset.asset_hash[1] as u128) << 64);
            dedupe_map.insert(hash128, idx as u64);
        }

        // Reconstruct original hashes from metadata if any
        for meta in &existing_metadata {
            let parse_meta = || -> Option<(u128, u64)> {
                let key = reader.get_string(meta.key_offset).ok()?;
                let idx_str = key.strip_prefix("oh_")?;
                let idx = idx_str.parse::<u64>().ok()?;
                let val_str = reader.get_string(meta.value_offset).ok()?;
                let orig_hash = u128::from_str_radix(val_str, 16).ok()?;
                Some((orig_hash, idx))
            };
            if let Some((orig_hash, idx)) = parse_meta() {
                dedupe_map.insert(orig_hash, idx);
            }
        }

        std::mem::drop(reader);

        let mut file = OpenOptions::new().read(true).write(true).open(&path)?;

        let index_start = header.footer_offset;
        file.seek(std::io::SeekFrom::Start(index_start))?;

        let writer = BufWriter::new(file);

        Ok(Self {
            writer,
            current_offset: index_start,
            assets: existing_assets,
            pages: existing_pages,
            sections: existing_sections,
            metadata: existing_metadata,
            string_pool,
            dedupe_map,
            string_map,
            guard_value: header.alignment,
            ream_value: header.ream_size,
            header_flags: header.flags,
        })
    }

    /// removes a section and all its pages from the builder state
    ///
    /// recursively deletes the section, any of its child sections, and all pages associated
    /// with them. adjusts the indices of subsequent sections and pages, and cleans up any
    /// unused assets that are no longer referenced by any pages.
    ///
    /// # Arguments
    ///
    /// * `title` - title of the section to remove
    ///
    /// # Returns
    ///
    /// `Ok(true)` if the section was found and removed, `Ok(false)` if not found
    ///
    /// # Errors
    ///
    /// returns an error if index calculations overflow
    pub fn remove_section(&mut self, title: &str) -> Result<bool> {
        let title_offset = match self.string_map.get(title) {
            Some(&offset) => offset,
            None => return Ok(false),
        };

        let target_idx = match self
            .sections
            .iter()
            .position(|s| s.section_title_offset == title_offset)
        {
            Some(idx) => idx,
            None => return Ok(false),
        };

        let mut sections_to_delete = vec![target_idx];
        let mut i = 0;
        while i < sections_to_delete.len() {
            let parent_idx = sections_to_delete[i];
            let parent_title_offset = self.sections[parent_idx].section_title_offset;

            for (idx, sec) in self.sections.iter().enumerate() {
                if sec.section_parent_offset == parent_title_offset
                    && !sections_to_delete.contains(&idx)
                {
                    sections_to_delete.push(idx);
                }
            }
            i = i.checked_add(1).ok_or_else(|| BbfError::IntegerOverflow {
                description: "section deletion iteration overflow".into(),
            })?;
        }

        let deleted_title_offsets: Vec<u64> = sections_to_delete
            .iter()
            .map(|&idx| self.sections[idx].section_title_offset)
            .collect();

        let mut pages_to_remove = Vec::new();
        for &sec_idx in &sections_to_delete {
            let sec = self.sections[sec_idx];
            let start_page = sec.section_start_index;

            let mut end_page = self.pages.len() as u64;
            for other_sec in &self.sections {
                if other_sec.section_start_index > start_page
                    && other_sec.section_start_index < end_page
                {
                    end_page = other_sec.section_start_index;
                }
            }

            if start_page < end_page {
                let mut p = start_page;
                while p < end_page {
                    if !pages_to_remove.contains(&p) {
                        pages_to_remove.push(p);
                    }
                    p = p.checked_add(1).ok_or_else(|| BbfError::IntegerOverflow {
                        description: "page removal indexing overflow".into(),
                    })?;
                }
            }
        }

        sections_to_delete.sort_unstable_by(|a, b| b.cmp(a));
        pages_to_remove.sort_unstable_by(|a, b| b.cmp(a));

        for &p_idx in &pages_to_remove {
            self.pages.remove(p_idx as usize);
        }

        for &sec_idx in &sections_to_delete {
            self.sections.remove(sec_idx);
        }

        for sec in &mut self.sections {
            let mut decrement: u64 = 0;
            for &p_idx in &pages_to_remove {
                if p_idx < sec.section_start_index {
                    decrement =
                        decrement
                            .checked_add(1)
                            .ok_or_else(|| BbfError::IntegerOverflow {
                                description: "section offset adjustment overflow".into(),
                            })?;
                }
            }
            sec.section_start_index = sec.section_start_index.saturating_sub(decrement);
        }

        self.metadata.retain(|meta| {
            let parent_off = meta.parent_offset;
            !deleted_title_offsets.contains(&parent_off)
        });

        let mut referenced_assets = HashSet::new();
        for page in &self.pages {
            referenced_assets.insert(page.asset_index);
        }

        let mut old_idx_to_orig_hash = HashMap::new();
        for (&orig_hash, &idx) in &self.dedupe_map {
            old_idx_to_orig_hash.insert(idx, orig_hash);
        }

        // Remove all old "oh_" metadata entries
        self.metadata.retain(|meta| {
            if let Some(key) = self
                .string_map
                .iter()
                .find(|&(_, &off)| off == meta.key_offset)
                .map(|(s, _)| s.as_str())
            {
                !key.starts_with("oh_")
            } else {
                true
            }
        });

        let mut asset_map = HashMap::new();
        let mut new_assets = Vec::new();
        let mut new_dedupe_map = HashMap::new();
        let mut new_oh_metadata = Vec::new();

        for (old_idx, asset) in self.assets.iter().enumerate() {
            let old_idx_u64 = old_idx as u64;
            if referenced_assets.contains(&old_idx_u64) {
                let new_idx_u64 = new_assets.len() as u64;
                asset_map.insert(old_idx_u64, new_idx_u64);
                new_assets.push(*asset);

                let orig_hash = old_idx_to_orig_hash
                    .get(&old_idx_u64)
                    .copied()
                    .unwrap_or_else(|| {
                        (asset.asset_hash[0] as u128) | ((asset.asset_hash[1] as u128) << 64)
                    });
                new_dedupe_map.insert(orig_hash, new_idx_u64);

                let processed_hash =
                    (asset.asset_hash[0] as u128) | ((asset.asset_hash[1] as u128) << 64);
                if orig_hash != processed_hash {
                    new_oh_metadata.push((new_idx_u64, orig_hash));
                }
            }
        }

        self.assets = new_assets;
        self.dedupe_map = new_dedupe_map;

        for (new_idx, orig_hash) in new_oh_metadata {
            let key = format!("oh_{}", new_idx);
            let val = format!("{:032x}", orig_hash);
            self.add_metadata(&key, &val, None);
        }

        for page in &mut self.pages {
            let asset_idx = page.asset_index;
            if let Some(&new_idx) = asset_map.get(&asset_idx) {
                page.asset_index = new_idx;
            }
        }

        Ok(true)
    }

    /// writes a struct directly to the buffered writer as raw bytes
    ///
    /// converts the struct to its raw byte representation and writes it to the file. this is used
    /// for writing fixed-size binary structures like headers and footers.
    ///
    /// # Arguments
    ///
    /// * `writer` - the buffered file writer
    /// * `data` - reference to the struct to write
    ///
    /// # Returns
    ///
    /// unit type on success, indicating the write operation completed
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - writing bytes to the writer fails
    ///
    /// # Safety
    ///
    /// uses unsafe to create a raw byte slice from the struct ptr. this is safe because the
    /// struct is #[repr(c, packed)] and all fields are simple types with no padding or refs.
    fn write_struct<T>(writer: &mut BufWriter<File>, data: &T) -> Result<()> {
        unsafe {
            let bytes =
                std::slice::from_raw_parts(data as *const T as *const u8, std::mem::size_of::<T>());
            writer.write_all(bytes)?;
        }
        Ok(())
    }

    /// aligns the current file offset to the specified alignment boundary
    ///
    /// calculates the padding needed to reach the next alignment boundary and writes zeros to fill
    /// the gap. this ensures assets are correctly aligned for efficient mem-mapped access.
    ///
    /// # Arguments
    ///
    /// * `alignment_bytes` - the alignment boundary in bytes (must be power of 2)
    ///
    /// # Returns
    ///
    /// unit type on success, indicating alignment padding was added
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - writing padding zeros fails
    /// - arithmetic operations overflow (protected by macroni_n_cheese::mathinator2000)
    #[macroni_n_cheese::mathinator2000]
    fn align_padding(&mut self, alignment_bytes: u64) -> Result<()> {
        let remainder = self.current_offset % alignment_bytes;
        if remainder == 0 {
            return Ok(());
        }

        let padding = alignment_bytes - remainder;
        let zeros = vec![0u8; padding as usize];
        self.writer.write_all(&zeros)?;
        self.current_offset += padding;
        Ok(())
    }

    /// calculates the 128-bit xxh3 hash of the given data
    ///
    /// computes a 128-bit hash using the xxh3 algo, used for asset deduplication and integrity
    /// verification.
    ///
    /// # Arguments
    ///
    /// * `data` - the byte slice to hash
    ///
    /// # Returns
    ///
    /// the 128-bit hash value as a u128
    pub fn calculate_hash_128(data: &[u8]) -> u128 {
        xxh3_128(data)
    }

    /// calculates the 64-bit xxh3 hash of the given data
    ///
    /// computes a 64-bit hash using the xxh3 algorithm, used for footer integrity verification.
    ///
    /// # Arguments
    ///
    /// * `data` - the byte slice to hash
    ///
    /// # Returns
    ///
    /// the 64-bit hash value as a u64
    pub fn calculate_hash_64(data: &[u8]) -> u64 {
        let mut hasher = Xxh3::new();
        hasher.update(data);
        hasher.digest()
    }

    /// adds a page (image) to the book
    ///
    /// reads the image file, calculates its hash, and either reuses an existing asset
    /// (deduplication) or adds a new asset entry. applies appropriate alignment based on file
    /// size and configuration. creates a page entry that references the asset.
    ///
    /// # Arguments
    ///
    /// * `image_path` - path to the image file to add
    /// * `page_flags` - flags for page-specific configuration
    /// * `asset_flags` - flags for asset-specific configuration
    ///
    /// # Returns
    ///
    /// unit type on success, indicating the page was added
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - reading the image file fails
    /// - arithmetic operations overflow (protected by macroni_n_cheese::mathinator2000)
    /// - writing image data to the buffer fails
    /// - aligning padding fails
    #[macroni_n_cheese::mathinator2000]
    /// adds a page from a file path
    ///
    /// reads the file and appends it to the builder state.
    #[macroni_n_cheese::mathinator2000]
    pub fn add_page<P: AsRef<Path>>(
        &mut self,
        image_path: P,
        page_flags: u32,
        asset_flags: u32,
    ) -> Result<()> {
        let data = std::fs::read(image_path.as_ref())?;
        self.add_page_bytes(
            &data,
            MediaType::from_extension(
                image_path
                    .as_ref()
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            ),
            page_flags,
            asset_flags,
        )
    }

    /// adds a page directly from memory bytes
    #[macroni_n_cheese::mathinator2000]
    pub fn add_page_bytes(
        &mut self,
        data: &[u8],
        media_type: MediaType,
        page_flags: u32,
        asset_flags: u32,
    ) -> Result<()> {
        self.add_page_bytes_processed(
            data,
            media_type,
            page_flags,
            asset_flags,
            &ImageProcessingOptions {
                target_width: None,
                compression: None,
            },
        )
    }

    /// adds a page from a file path with processing options (resize/compression)
    #[macroni_n_cheese::mathinator2000]
    pub fn add_page_processed<P: AsRef<Path>>(
        &mut self,
        image_path: P,
        page_flags: u32,
        asset_flags: u32,
        options: &ImageProcessingOptions,
    ) -> Result<()> {
        let data = std::fs::read(image_path.as_ref())?;
        let media_type = MediaType::from_extension(
            image_path
                .as_ref()
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or(""),
        );
        self.add_page_bytes_processed(&data, media_type, page_flags, asset_flags, options)
    }

    /// adds a page directly from memory bytes with processing options (resize/compression)
    #[macroni_n_cheese::mathinator2000]
    pub fn add_page_bytes_processed(
        &mut self,
        original_data: &[u8],
        fallback_media_type: MediaType,
        page_flags: u32,
        asset_flags: u32,
        options: &ImageProcessingOptions,
    ) -> Result<()> {
        let hash_128 = Self::calculate_hash_128(original_data);

        let asset_index = if let Some(&idx) = self.dedupe_map.get(&hash_128) {
            idx
        } else {
            let (processed_data, media_type) =
                self.process_and_resize_image(original_data, options, fallback_media_type)?;

            let alignment_bytes = 1u64 << self.guard_value;
            let threshold_bytes = 1u64 << self.ream_value;

            let variable_align = self.header_flags & BBF_VARIABLE_REAM_SIZE_FLAG != 0;

            let actual_alignment =
                if variable_align && (processed_data.len() as u64) < threshold_bytes {
                    8
                } else {
                    alignment_bytes
                };

            self.align_padding(actual_alignment)?;

            let processed_hash_128 = Self::calculate_hash_128(&processed_data);

            let asset = AssetEntry {
                file_offset: self.current_offset,
                asset_hash: [processed_hash_128 as u64, (processed_hash_128 >> 64) as u64],
                file_size: processed_data.len() as u64,
                flags: asset_flags,
                reserved_value: 0,
                media_type: media_type as u8,
                reserved: [0; 9],
            };

            self.writer.write_all(&processed_data)?;
            self.current_offset = self
                .current_offset
                .checked_add(processed_data.len() as u64)
                .ok_or_else(|| BbfError::IntegerOverflow {
                    description: "asset offset calculation overflow".into(),
                })?;

            let idx = self.assets.len() as u64;
            self.assets.push(asset);
            self.dedupe_map.insert(hash_128, idx);

            // Store original hash in metadata if image was processed (differing hashes)
            if hash_128 != processed_hash_128 {
                let key = format!("oh_{}", idx);
                let val = format!("{:032x}", hash_128);
                self.add_metadata(&key, &val, None);
            }
            idx
        };

        self.pages.push(PageEntry {
            asset_index,
            flags: page_flags,
            reserved: [0; 4],
        });

        Ok(())
    }

    /// processes, resizes (by width, maintaining aspect ratio), and/or compresses an image
    fn process_and_resize_image(
        &self,
        original_bytes: &[u8],
        options: &ImageProcessingOptions,
        fallback_media_type: MediaType,
    ) -> Result<(Vec<u8>, MediaType)> {
        use image::ImageFormat;

        // If neither resize nor compression is requested, just return the original bytes
        // and guess their media type, falling back to fallback_media_type.
        if options.target_width.is_none() && options.compression.is_none() {
            let format_res = image::guess_format(original_bytes);
            let media_type = match format_res {
                Ok(format) => match format {
                    ImageFormat::Jpeg => MediaType::Jpg,
                    ImageFormat::Png => MediaType::Png,
                    ImageFormat::WebP => MediaType::Webp,
                    ImageFormat::Bmp => MediaType::Bmp,
                    ImageFormat::Gif => MediaType::Gif,
                    ImageFormat::Tiff => MediaType::Tiff,
                    ImageFormat::Avif => MediaType::Avif,
                    _ => fallback_media_type,
                },
                Err(_) => fallback_media_type,
            };
            return Ok((original_bytes.to_vec(), media_type));
        }

        // 1. Decode original image bytes to raw RGBA8 pixels.
        //
        // JPEG is decoded via mozjpeg (already a direct dependency for encoding)
        // to avoid pulling in zune-jpeg as a second JPEG library.
        // PNG and WebP are decoded via the `image` crate (features still enabled).
        let format = image::guess_format(original_bytes).map_err(|e| BbfError::Other {
            message: format!("Failed to guess image format: {}", e),
        })?;

        let (raw_rgba8, width, height) = if format == ImageFormat::Jpeg {
            // Decode JPEG → RGBA8 using mozjpeg decompress
            let decomp = std::panic::catch_unwind(|| -> Option<(Vec<u8>, usize, usize)> {
                let d = mozjpeg::Decompress::with_markers(mozjpeg::ALL_MARKERS)
                    .from_mem(original_bytes)
                    .ok()?;
                let w = d.width();
                let h = d.height();
                let mut rgba = d.rgba().ok()?;
                let pixels: Vec<[u8; 4]> = rgba.read_scanlines().ok()?;
                rgba.finish().ok()?;
                let flat: Vec<u8> = pixels.into_iter().flatten().collect();
                Some((flat, w, h))
            });

            let (pixels, w, h) = decomp
                .map_err(|_| BbfError::Other {
                    message: "MozJPEG JPEG decode panicked".into(),
                })?
                .ok_or_else(|| BbfError::Other {
                    message: "MozJPEG JPEG decode failed".into(),
                })?;
            (pixels, w as u32, h as u32)
        } else {
            // PNG / WebP / other — decode via `image` crate
            let dyn_img = image::load_from_memory(original_bytes).map_err(|e| BbfError::Other {
                message: format!("Failed to decode image: {}", e),
            })?;
            let (w, h) = dyn_img.dimensions();
            (dyn_img.into_rgba8().into_raw(), w, h)
        };

        // 2. Perform resize if target_width is requested
        let (resized_pixels, new_width, new_height) = if let Some(target_w) = options.target_width {
            // Resize proportionally by width
            let scale_factor = target_w as f64 / width as f64;
            let target_h = (height as f64 * scale_factor).round() as u32;

            let src_img = fast_image_resize::Image::from_vec_u8(
                std::num::NonZeroU32::new(width).ok_or_else(|| BbfError::Other {
                    message: "Invalid original image width".into(),
                })?,
                std::num::NonZeroU32::new(height).ok_or_else(|| BbfError::Other {
                    message: "Invalid original image height".into(),
                })?,
                raw_rgba8,
                fast_image_resize::PixelType::U8x4,
            )
            .map_err(|e| BbfError::Other {
                message: format!("Failed to create source image view: {}", e),
            })?;

            let mut dst_img = fast_image_resize::Image::new(
                std::num::NonZeroU32::new(target_w).ok_or_else(|| BbfError::Other {
                    message: "Invalid target image width".into(),
                })?,
                std::num::NonZeroU32::new(target_h).ok_or_else(|| BbfError::Other {
                    message: "Invalid target image height".into(),
                })?,
                src_img.pixel_type(),
            );

            // Resizer with Lanczos3
            let mut resizer = fast_image_resize::Resizer::new(
                fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3),
            );
            resizer
                .resize(&src_img.view(), &mut dst_img.view_mut())
                .map_err(|e| BbfError::Other {
                    message: format!("Image resize operation failed: {}", e),
                })?;

            (dst_img.into_vec(), target_w, target_h)
        } else {
            // No resize requested, keep original pixels as RGBA8
            (raw_rgba8, width, height)
        };

        // 3. Compress / Encode the image
        // First determine target format and quality
        let (target_format, quality) = match options.compression {
            Some(comp) => (comp.format, comp.quality),
            None => {
                // If compression is None, preserve the original format
                let target_fmt = match format {
                    ImageFormat::Jpeg => OutputFormat::Jpeg,
                    ImageFormat::WebP => OutputFormat::Webp,
                    ImageFormat::Png => OutputFormat::Png,
                    _ => OutputFormat::Webp,
                };
                (target_fmt, 100)
            }
        };

        match target_format {
            OutputFormat::Jpeg => {
                // Encode using MozJPEG (RGB format)
                // Convert RGBA8 to RGB8 first
                let cap = (new_width as usize)
                    .checked_mul(new_height as usize)
                    .and_then(|c| c.checked_mul(3))
                    .ok_or_else(|| BbfError::IntegerOverflow {
                        description: "rgb buffer size calculation overflow".into(),
                    })?;
                let mut rgb_pixels = Vec::with_capacity(cap);
                for chunk in resized_pixels.chunks_exact(4) {
                    rgb_pixels.push(chunk[0]);
                    rgb_pixels.push(chunk[1]);
                    rgb_pixels.push(chunk[2]);
                }

                let jpeg_bytes = std::panic::catch_unwind(|| {
                    let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
                    comp.set_size(new_width as usize, new_height as usize);
                    comp.set_quality(quality as f32);
                    let mut comp_writer = comp.start_compress(Vec::new()).ok()?;
                    comp_writer.write_scanlines(&rgb_pixels).ok()?;
                    comp_writer.finish().ok()
                });

                let data = jpeg_bytes
                    .map_err(|_| BbfError::Other {
                        message: "MozJPEG encoding failed inside catch_unwind panic handler".into(),
                    })?
                    .ok_or_else(|| BbfError::Other {
                        message: "MozJPEG writer failed to output compressed bytes".into(),
                    })?;

                Ok((data, MediaType::Jpg))
            }
            OutputFormat::Webp => {
                // Encode using WebP (RGB or RGBA format depending on transparency)
                let encoder = webp::Encoder::from_rgba(&resized_pixels, new_width, new_height);
                let webp_memory = encoder.encode(quality as f32);
                Ok((webp_memory.to_vec(), MediaType::Webp))
            }
            OutputFormat::Png => {
                // Encode using default PNG encoder from crate `image`
                let mut png_bytes = Vec::new();
                let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
                use image::ImageEncoder;
                encoder
                    .write_image(
                        &resized_pixels,
                        new_width,
                        new_height,
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| BbfError::Other {
                        message: format!("PNG encoding failed: {}", e),
                    })?;
                Ok((png_bytes, MediaType::Png))
            }
        }
    }

    /// defragments (packs) a BBF file, copying only referenced assets to reclaim deleted space
    ///
    /// reads the file at `input_path` and writes a clean, optimized copy at `output_path` that
    /// physically removes all unreferenced/orphaned image data left behind by deleted chapters.
    ///
    /// # Arguments
    ///
    /// * `input_path` - path to the existing fragmented BBF file
    /// * `output_path` - path where the defragmented BBF file will be saved
    ///
    /// # Errors
    ///
    /// returns an error if reading from input, writing to output, or parsing fails
    pub fn pack<P1: AsRef<Path>, P2: AsRef<Path>>(input_path: P1, output_path: P2) -> Result<()> {
        let reader = BbfReader::open(&input_path)?;
        let header = *reader.header();

        let mut builder = BbfBuilder::new(
            &output_path,
            header.alignment,
            header.ream_size,
            header.flags,
        )?;

        let assets = reader.assets()?;
        let pages = reader.pages()?;
        let sections = reader.sections()?;
        let metadata = reader.metadata()?;

        for page in pages {
            let old_asset_idx = page.asset_index;
            let asset =
                assets
                    .get(old_asset_idx as usize)
                    .ok_or_else(|| BbfError::InvalidOffset {
                        description: format!("Page asset index {} out of bounds", old_asset_idx),
                    })?;
            let asset_data = reader.get_asset_data(asset)?;
            let media_type = MediaType::from(asset.media_type);

            builder.add_page_bytes(asset_data, media_type, page.flags, asset.flags)?;
        }

        for sec in sections {
            let title = reader.get_string(sec.section_title_offset)?;
            let parent = if sec.section_parent_offset == u64::MAX {
                None
            } else {
                Some(reader.get_string(sec.section_parent_offset)?)
            };
            builder.add_section(title, sec.section_start_index, parent);
        }

        for meta in metadata {
            let key = reader.get_string(meta.key_offset)?;
            let val = reader.get_string(meta.value_offset)?;
            let parent = if meta.parent_offset == u64::MAX {
                None
            } else {
                Some(reader.get_string(meta.parent_offset)?)
            };
            builder.add_metadata(key, val, parent);
        }

        builder.finalize()?;
        Ok(())
    }

    /// gets or adds a string to the string pool
    ///
    /// checks if the string already exists in the pool and returns its offset, or adds it as a
    /// null-terminated string if new. this enables efficient storage of repeated strings like
    /// section titles and metadata keys.
    ///
    /// # Arguments
    ///
    /// * `s` - the string to add or retrieve
    ///
    /// # Returns
    ///
    /// the byte offset of the string in the string pool
    fn get_or_add_string(&mut self, s: &str) -> u64 {
        if let Some(&offset) = self.string_map.get(s) {
            return offset;
        }

        let offset = self.string_pool.len() as u64;
        self.string_pool.extend_from_slice(s.as_bytes());
        self.string_pool.push(0);
        self.string_map.insert(s.to_string(), offset);
        offset
    }

    /// adds a section (chapter/part) to the book
    ///
    /// creates a section entry with a title, starting page index, and optional parent section.
    /// sections organize pages into hierarchical structures like chapters and sub-chapters.
    ///
    /// # Arguments
    ///
    /// * `title` - the section title (stored in string pool)
    /// * `start_index` - the first page index in this section
    /// * `parent` - optional parent section title for hierarchical organization
    ///
    /// # Returns
    ///
    /// unit type on success (sections are stored internally)
    pub fn add_section(&mut self, title: &str, start_index: u64, parent: Option<&str>) {
        let title_offset = self.get_or_add_string(title);
        let parent_offset = parent
            .map(|p| self.get_or_add_string(p))
            .unwrap_or(u64::MAX);

        self.sections.push(Section {
            section_title_offset: title_offset,
            section_start_index: start_index,
            section_parent_offset: parent_offset,
            reserved: [0; 8],
        });
    }

    /// adds a metadata key-val pair to the book
    ///
    /// stores arbitrary metadata like author, title, publisher, or isbn. metadata can optionally
    /// be associated with a parent section.
    ///
    /// # Arguments
    ///
    /// * `key` - the metadata key (stored in string pool)
    /// * `val` - the metadata val (stored in string pool)
    /// * `parent` - optional parent section for section-specific metadata
    ///
    /// # Returns
    ///
    /// unit type on success (metadata is stored internally)
    pub fn add_metadata(&mut self, key: &str, val: &str, parent: Option<&str>) {
        let key_offset = self.get_or_add_string(key);
        let val_offset = self.get_or_add_string(val);
        let parent_offset = parent
            .map(|p| self.get_or_add_string(p))
            .unwrap_or(u64::MAX);

        self.metadata.push(Metadata {
            key_offset,
            value_offset: val_offset,
            parent_offset,
            reserved: [0; 8],
        });
    }

    /// finalizes the book file and writes all indices
    ///
    /// writes all asset, page, section, and metadata tables to the file, followed by the string
    /// pool. calculates an integrity hash over all index data, writes the footer with all
    /// offsets and counts, then seeks back to the beginning to update the header with final
    /// values. flushes and syncs all data to disk.
    ///
    /// # Returns
    ///
    /// unit type on success, indicating the BBF file is complete and ready for use
    ///
    /// # Errors
    ///
    /// returns an error if:
    /// - writing any table data fails
    /// - arithmetic operations overflow (protected by macroni_n_cheese::mathinator2000)
    /// - writing the footer fails
    /// - flushing the buffer fails
    /// - syncing to disk fails
    /// - extracting the inner file from bufwriter fails
    /// - seeking to the start of the file fails
    /// - writing the updated header fails
    #[macroni_n_cheese::mathinator2000]
    pub fn finalize(mut self) -> Result<()> {
        let mut hasher = Xxh3::new();

        let assets_bytes = unsafe {
            std::slice::from_raw_parts(
                self.assets.as_ptr() as *const u8,
                self.assets.len() * std::mem::size_of::<AssetEntry>(),
            )
        };
        let offset_assets = self.current_offset;
        self.writer.write_all(assets_bytes)?;
        hasher.update(assets_bytes);
        self.current_offset += assets_bytes.len() as u64;

        let pages_bytes = unsafe {
            std::slice::from_raw_parts(
                self.pages.as_ptr() as *const u8,
                self.pages.len() * std::mem::size_of::<PageEntry>(),
            )
        };
        let offset_pages = self.current_offset;
        self.writer.write_all(pages_bytes)?;
        hasher.update(pages_bytes);
        self.current_offset += pages_bytes.len() as u64;

        let sections_bytes = unsafe {
            std::slice::from_raw_parts(
                self.sections.as_ptr() as *const u8,
                self.sections.len() * std::mem::size_of::<Section>(),
            )
        };
        let offset_sections = self.current_offset;
        self.writer.write_all(sections_bytes)?;
        hasher.update(sections_bytes);
        self.current_offset += sections_bytes.len() as u64;

        let metadata_bytes = unsafe {
            std::slice::from_raw_parts(
                self.metadata.as_ptr() as *const u8,
                self.metadata.len() * std::mem::size_of::<Metadata>(),
            )
        };
        let offset_meta = self.current_offset;
        self.writer.write_all(metadata_bytes)?;
        hasher.update(metadata_bytes);
        self.current_offset += metadata_bytes.len() as u64;

        let offset_strings = self.current_offset;
        let str_pool_size = self.string_pool.len() as u64;
        if str_pool_size > 0 {
            self.writer.write_all(&self.string_pool)?;
            hasher.update(&self.string_pool);
            self.current_offset += str_pool_size;
        }

        let index_hash = hasher.digest();
        let footer_offset = self.current_offset;

        let footer = BbfFooter {
            asset_offset: offset_assets,
            page_offset: offset_pages,
            section_offset: offset_sections,
            meta_offset: offset_meta,
            expansion_offset: 0,
            string_pool_offset: offset_strings,
            string_pool_size: str_pool_size,
            asset_count: self.assets.len() as u64,
            page_count: self.pages.len() as u64,
            section_count: self.sections.len() as u64,
            meta_count: self.metadata.len() as u64,
            expansion_count: 0,
            flags: 0,
            footer_len: std::mem::size_of::<BbfFooter>() as u8,
            padding: [0; 3],
            footer_hash: index_hash,
            reserved: [0; 144],
        };

        Self::write_struct(&mut self.writer, &footer)?;

        self.writer.flush()?;
        self.writer.get_mut().sync_all()?;

        let mut file = self.writer.into_inner()?;
        let total_len = footer_offset
            .checked_add(std::mem::size_of::<BbfFooter>() as u64)
            .ok_or_else(|| BbfError::IntegerOverflow {
                description: "file size calculation overflow".into(),
            })?;
        file.set_len(total_len)?;
        file.seek(std::io::SeekFrom::Start(0))?;

        let header = BbfHeader {
            magic: *MAGIC,
            version: VERSION,
            header_len: std::mem::size_of::<BbfHeader>() as u16,
            flags: self.header_flags,
            alignment: self.guard_value,
            ream_size: self.ream_value,
            reserved_extra: 0,
            footer_offset,
            reserved: [0; 40],
        };

        unsafe {
            let bytes = std::slice::from_raw_parts(
                &header as *const BbfHeader as *const u8,
                std::mem::size_of::<BbfHeader>(),
            );
            file.write_all(bytes)?;
        }

        file.sync_all()?;
        Ok(())
    }

    /// returns the current number of assets
    ///
    /// # Returns
    ///
    /// count of unique assets added (after deduplication)
    pub const fn asset_count(&self) -> usize {
        self.assets.len()
    }

    /// returns the current number of pages
    ///
    /// # Returns
    ///
    /// count of pages added to the book
    pub const fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// returns the current number of sections
    ///
    /// # Returns
    ///
    /// count of sections added to the book
    pub const fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// returns the current number of metadata entries
    ///
    /// # Returns
    ///
    /// count of metadata key-value pairs added
    pub const fn metadata_count(&self) -> usize {
        self.metadata.len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(unused, clippy::missing_panics_doc)]
    use {
        super::*,
        assert2::check as assert,
        std::io::Write,
        tempfile::{NamedTempFile, TempPath},
    };

    fn create_test_image(extension: &str, size: usize) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        let data = vec![0u8; size];

        file.write_all(&data).unwrap();
        file.flush().unwrap();

        let path = file.path().with_extension(extension);
        std::fs::copy(file.path(), &path).unwrap();
        NamedTempFile::from_parts(file.into_parts().0, TempPath::from_path(path))
    }

    #[test]
    fn test_builder_creates_valid_file() {
        let temp_output = NamedTempFile::new().unwrap();
        let builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
        assert!(builder.asset_count() == 0);
        assert!(builder.page_count() == 0);
    }

    #[test]
    fn test_builder_append() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image1 = create_test_image("png", 1024);
        let test_image2 = create_test_image("png", 2048);

        // Step 1: Create initial book with 1 page
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            builder.add_page(test_image1.path(), 0, 0).unwrap();
            builder.add_section("Chapter 1", 0, None);
            builder.add_metadata("Title", "Test Manga", None);
            builder.finalize().unwrap();
        }

        // Step 2: Open in append mode and add second page / chapter
        {
            let mut builder = BbfBuilder::open_append(temp_output.path()).unwrap();
            assert!(builder.page_count() == 1);
            assert!(builder.asset_count() == 1);
            assert!(builder.section_count() == 1);
            assert!(builder.metadata_count() == 1);

            builder.add_page(test_image2.path(), 1, 1).unwrap();
            builder.add_section("Chapter 2", 1, None);
            builder.finalize().unwrap();
        }

        // Step 3: Read back and verify all contents
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 2);
            assert!(reader.asset_count() == 2);

            let sections = reader.sections().unwrap();
            assert!(sections.len() == 2);
            assert!(reader.get_string(sections[0].section_title_offset).unwrap() == "Chapter 1");
            assert!(reader.get_string(sections[1].section_title_offset).unwrap() == "Chapter 2");

            let metadata = reader.metadata().unwrap();
            assert!(metadata.len() == 1);
            assert!(reader.get_string(metadata[0].key_offset).unwrap() == "Title");
            assert!(reader.get_string(metadata[0].value_offset).unwrap() == "Test Manga");

            assert!(reader.verify_integrity().unwrap());
        }
    }

    #[test]
    fn test_builder_remove_section() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image1 = create_test_image("png", 1024);
        let test_image2 = create_test_image("png", 2048);
        let test_image3 = create_test_image("png", 3072);

        // Step 1: Create a book with 3 pages in 3 chapters
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            builder.add_page(test_image1.path(), 0, 0).unwrap();
            builder.add_section("Chapter 1", 0, None);
            builder.add_page(test_image2.path(), 1, 1).unwrap();
            builder.add_section("Chapter 2", 1, None);
            builder.add_page(test_image3.path(), 2, 2).unwrap();
            builder.add_section("Chapter 3", 2, None);
            builder.finalize().unwrap();
        }

        // Step 2: Open in append mode and remove Chapter 2
        {
            let mut builder = BbfBuilder::open_append(temp_output.path()).unwrap();
            assert!(builder.page_count() == 3);
            assert!(builder.section_count() == 3);

            let removed = builder.remove_section("Chapter 2").unwrap();
            assert!(removed);

            // Should now have 2 pages and 2 sections (Chapter 1 and Chapter 3)
            assert!(builder.page_count() == 2);
            assert!(builder.section_count() == 2);

            // Check that Chapter 3 start index shifted from 2 to 1 (since 1 page was removed before it)
            let start_idx = builder.sections[1].section_start_index;
            assert!(start_idx == 1);

            builder.finalize().unwrap();
        }

        // Step 3: Read back and verify
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 2);
            assert!(reader.asset_count() == 2); // The unused asset should be garbage-collected!

            let sections = reader.sections().unwrap();
            assert!(sections.len() == 2);
            assert!(reader.get_string(sections[0].section_title_offset).unwrap() == "Chapter 1");
            assert!(reader.get_string(sections[1].section_title_offset).unwrap() == "Chapter 3");
            let start_idx = sections[1].section_start_index;
            assert!(start_idx == 1);

            assert!(reader.verify_integrity().unwrap());
        }
    }

    #[test]
    fn test_builder_pack() {
        let temp_input = NamedTempFile::new().unwrap();
        let temp_output = NamedTempFile::new().unwrap();
        let test_image1 = create_test_image("png", 1024);
        let test_image2 = create_test_image("png", 2048);
        let test_image3 = create_test_image("png", 3072);

        // Step 1: Create a book with 3 pages in 3 chapters
        {
            let mut builder = BbfBuilder::with_defaults(temp_input.path()).unwrap();
            builder.add_page(test_image1.path(), 0, 0).unwrap();
            builder.add_section("Chapter 1", 0, None);
            builder.add_page(test_image2.path(), 1, 1).unwrap();
            builder.add_section("Chapter 2", 1, None);
            builder.add_page(test_image3.path(), 2, 2).unwrap();
            builder.add_section("Chapter 3", 2, None);
            builder.finalize().unwrap();
        }

        // Step 2: Remove Chapter 2 (leaves image data bytes in file, but removes from index)
        {
            let mut builder = BbfBuilder::open_append(temp_input.path()).unwrap();
            builder.remove_section("Chapter 2").unwrap();
            builder.finalize().unwrap();
        }

        let input_size = std::fs::metadata(temp_input.path()).unwrap().len();

        // Step 3: Run pack to generate defragmented output
        BbfBuilder::pack(temp_input.path(), temp_output.path()).unwrap();

        let output_size = std::fs::metadata(temp_output.path()).unwrap().len();

        // Output size MUST be physically smaller than input size since Chapter 2's image bytes are stripped!
        assert!(output_size < input_size);

        // Step 4: Verify the packed file has correct contents
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 2);
            assert!(reader.asset_count() == 2);

            let sections = reader.sections().unwrap();
            assert!(sections.len() == 2);
            assert!(reader.get_string(sections[0].section_title_offset).unwrap() == "Chapter 1");
            assert!(reader.get_string(sections[1].section_title_offset).unwrap() == "Chapter 3");

            let start_idx = sections[1].section_start_index;
            assert!(start_idx == 1);

            assert!(reader.verify_integrity().unwrap());
        }
    }

    fn create_valid_test_image(
        width: u32,
        height: u32,
        format: image::ImageFormat,
    ) -> NamedTempFile {
        use image::{ImageBuffer, Rgba};
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::new(width, height);
        let temp = NamedTempFile::new().unwrap();
        let extension = match format {
            image::ImageFormat::Png => "png",
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::WebP => "webp",
            _ => "png",
        };
        let path = temp.path().with_extension(extension);
        img.save_with_format(&path, format).unwrap();
        NamedTempFile::from_parts(temp.into_parts().0, TempPath::from_path(path))
    }

    #[test]
    fn test_builder_image_processing() {
        let temp_output = NamedTempFile::new().unwrap();
        let original_image = create_valid_test_image(100, 100, image::ImageFormat::Png);

        // 1. Build a BBF with image processing: resize to width 50, compress to Webp (quality 80)
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            let options = ImageProcessingOptions {
                target_width: Some(50),
                compression: Some(CompressionOptions {
                    format: OutputFormat::Webp,
                    quality: 80,
                }),
            };
            builder
                .add_page_processed(original_image.path(), 0, 0, &options)
                .unwrap();
            builder.finalize().unwrap();
        }

        // 2. Read back and verify that the stored asset is indeed a WebP image with width 50
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 1);
            assert!(reader.asset_count() == 1);

            let assets = reader.assets().unwrap();
            let asset = &assets[0];

            // Verify media type is Webp
            assert!(asset.media_type == MediaType::Webp as u8);

            // Read the asset bytes and decode to check dimensions
            let data = reader.get_asset_data(asset).unwrap();
            let img = image::load_from_memory(data).unwrap();

            // Should be 50x50 because original was 100x100 resized proportionally by width to 50
            assert!(img.width() == 50);
            assert!(img.height() == 50);
        }
    }

    #[test]
    fn test_builder_image_processing_variations() {
        let temp_output = NamedTempFile::new().unwrap();
        let original_image = create_valid_test_image(100, 100, image::ImageFormat::Png);

        // Variation 1: Only Resize (no compression, preserves original format/PNG)
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            let options = ImageProcessingOptions {
                target_width: Some(60),
                compression: None,
            };
            builder
                .add_page_processed(original_image.path(), 0, 0, &options)
                .unwrap();
            builder.finalize().unwrap();
        }

        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            let assets = reader.assets().unwrap();
            assert!(assets[0].media_type == MediaType::Png as u8);

            let data = reader.get_asset_data(&assets[0]).unwrap();
            let img = image::load_from_memory(data).unwrap();
            assert!(img.width() == 60);
            assert!(img.height() == 60);
        }

        // Variation 2: Only Compress (no resize, target Jpeg quality 75)
        let temp_output2 = NamedTempFile::new().unwrap();
        {
            let mut builder = BbfBuilder::with_defaults(temp_output2.path()).unwrap();
            let options = ImageProcessingOptions {
                target_width: None,
                compression: Some(CompressionOptions {
                    format: OutputFormat::Jpeg,
                    quality: 75,
                }),
            };
            builder
                .add_page_processed(original_image.path(), 0, 0, &options)
                .unwrap();
            builder.finalize().unwrap();
        }

        {
            let reader = BbfReader::open(temp_output2.path()).unwrap();
            let assets = reader.assets().unwrap();
            assert!(assets[0].media_type == MediaType::Jpg as u8);

            let data = reader.get_asset_data(&assets[0]).unwrap();
            let img = image::load_from_memory(data).unwrap();
            assert!(img.width() == 100);
            assert!(img.height() == 100);
        }
    }

    #[test]
    fn test_real_image_resize_and_compress() {
        let temp_output = NamedTempFile::new().unwrap();
        let real_image_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test_manga.jpg");

        // Assert that the image file exists
        assert!(
            std::path::Path::new(real_image_path).exists(),
            "Real image fixture not found"
        );

        // 1. Build a BBF by resizing the real image to width 400 and compressing to Webp (quality 85)
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            let options = ImageProcessingOptions {
                target_width: Some(400),
                compression: Some(CompressionOptions {
                    format: OutputFormat::Webp,
                    quality: 85,
                }),
            };
            builder
                .add_page_processed(real_image_path, 0, 0, &options)
                .unwrap();
            builder.finalize().unwrap();
        }

        // 2. Read back and verify the processed image properties
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 1);

            let assets = reader.assets().unwrap();
            assert!(assets[0].media_type == MediaType::Webp as u8);

            let data = reader.get_asset_data(&assets[0]).unwrap();
            let img = image::load_from_memory(data).unwrap();

            // Check that it was resized to width 400
            assert!(img.width() == 400);

            // Check that height is scaled proportionally (since original is 9:16, 400 * 16 / 9 = ~711)
            let height = img.height();
            assert!(height > 650 && height < 750);

            assert!(reader.verify_integrity().unwrap());
        }
    }

    #[test]
    fn test_deduplication_on_append_processed() {
        let temp_output = NamedTempFile::new().unwrap();
        let original_image = create_valid_test_image(100, 100, image::ImageFormat::Png);

        let options = ImageProcessingOptions {
            target_width: Some(50),
            compression: Some(CompressionOptions {
                format: OutputFormat::Webp,
                quality: 80,
            }),
        };

        // 1. Create a BBF, add the image as Page 0 (processed)
        {
            let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
            builder
                .add_page_processed(original_image.path(), 0, 0, &options)
                .unwrap();
            builder.finalize().unwrap();
        }

        // 2. Open in append mode and add the EXACT SAME image as Page 1 (processed)
        {
            let mut builder = BbfBuilder::open_append(temp_output.path()).unwrap();

            // Deduplication MUST detect that this image is a duplicate and reuse the existing asset!
            builder
                .add_page_processed(original_image.path(), 1, 0, &options)
                .unwrap();

            assert!(builder.asset_count() == 1); // Asset count should still be 1 (deduplicated!)
            builder.finalize().unwrap();
        }

        // 3. Verify
        {
            let reader = BbfReader::open(temp_output.path()).unwrap();
            assert!(reader.page_count() == 2);
            assert!(reader.asset_count() == 1);
            assert!(reader.verify_integrity().unwrap());
        }
    }

    #[test]
    fn test_builder_rejects_excessive_alignment() {
        let temp_output = NamedTempFile::new().unwrap();
        let result = BbfBuilder::new(temp_output.path(), 17, 12, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_builder_rejects_excessive_ream_size() {
        let temp_output = NamedTempFile::new().unwrap();
        let result = BbfBuilder::new(temp_output.path(), 12, 17, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_hash_calculation_128() {
        let data1 = b"test data";
        let data2 = b"test data";
        let data3 = b"different data";

        let hash1 = BbfBuilder::calculate_hash_128(data1);
        let hash2 = BbfBuilder::calculate_hash_128(data2);
        let hash3 = BbfBuilder::calculate_hash_128(data3);

        assert!(hash1 == hash2);
        assert!(hash1 != hash3);
    }

    #[test]
    fn test_hash_calculation_64() {
        let data1 = b"test data";
        let data2 = b"test data";
        let data3 = b"different data";

        let hash1 = BbfBuilder::calculate_hash_64(data1);
        let hash2 = BbfBuilder::calculate_hash_64(data2);
        let hash3 = BbfBuilder::calculate_hash_64(data3);

        assert!(hash1 == hash2);
        assert!(hash1 != hash3);
    }

    #[test]
    fn test_add_single_page() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image = create_test_image("png", 1024);
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_page(test_image.path(), 0, 0).unwrap();

        assert!(builder.page_count() == 1);
        assert!(builder.asset_count() == 1);
    }

    #[test]
    fn test_asset_deduplication() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image = create_test_image("png", 1024);
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_page(test_image.path(), 0, 0).unwrap();
        builder.add_page(test_image.path(), 0, 0).unwrap();

        assert!(builder.page_count() == 2);
        assert!(builder.asset_count() == 1);
    }

    #[test]
    fn test_multiple_unique_assets() {
        let temp_output = NamedTempFile::new().unwrap();
        let image1 = create_test_image("png", 1024);
        let image2 = create_test_image("jpg", 2048);
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_page(image1.path(), 0, 0).unwrap();
        builder.add_page(image2.path(), 0, 0).unwrap();

        assert!(builder.page_count() == 2);
        assert!(builder.asset_count() == 2);
    }

    #[test]
    fn test_string_pooling() {
        let temp_output = NamedTempFile::new().unwrap();
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        let offset1 = builder.get_or_add_string("Chapter 1");
        let offset2 = builder.get_or_add_string("Chapter 1");
        let offset3 = builder.get_or_add_string("Chapter 2");

        assert!(offset1 == offset2);
        assert!(offset1 != offset3);
    }

    #[test]
    fn test_add_section() {
        let temp_output = NamedTempFile::new().unwrap();
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_section("Chapter 1", 0, None);
        assert!(builder.section_count() == 1);

        builder.add_section("Chapter 2", 10, Some("Part 1"));
        assert!(builder.section_count() == 2);
    }

    #[test]
    fn test_add_metadata() {
        let temp_output = NamedTempFile::new().unwrap();
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_metadata("author", "Test Author", None);
        assert!(builder.metadata_count() == 1);

        builder.add_metadata("title", "Test Book", None);
        assert!(builder.metadata_count() == 2);
    }

    #[test]
    fn test_media_type_from_extension() {
        assert!(MediaType::from_extension("png") == MediaType::Png);
        assert!(MediaType::from_extension(".png") == MediaType::Png);
        assert!(MediaType::from_extension("PNG") == MediaType::Png);
        assert!(MediaType::from_extension("jpg") == MediaType::Jpg);
        assert!(MediaType::from_extension("jpeg") == MediaType::Jpg);
        assert!(MediaType::from_extension("avif") == MediaType::Avif);
        assert!(MediaType::from_extension("webp") == MediaType::Webp);
        assert!(MediaType::from_extension("unknown") == MediaType::Unknown);
    }

    #[test]
    fn test_finalize_creates_valid_file() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image = create_test_image("png", 1024);
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_page(test_image.path(), 0, 0).unwrap();
        builder.add_section("Chapter 1", 0, None);
        builder.add_metadata("title", "Test Book", None);
        builder.finalize().unwrap();

        let metadata = std::fs::metadata(temp_output.path()).unwrap();
        assert!(metadata.len() > 0);
    }

    #[test]
    fn test_variable_ream_size_alignment() {
        let temp_output = NamedTempFile::new().unwrap();
        let small_image = create_test_image("png", 100);
        let large_image = create_test_image("jpg", 100000);

        let mut builder =
            BbfBuilder::new(temp_output.path(), 12, 10, BBF_VARIABLE_REAM_SIZE_FLAG).unwrap();

        builder.add_page(small_image.path(), 0, 0).unwrap();
        builder.add_page(large_image.path(), 0, 0).unwrap();

        assert!(builder.page_count() == 2);
        assert!(builder.asset_count() == 2);
    }

    #[test]
    fn test_finalize_empty_book() {
        let temp_output = NamedTempFile::new().unwrap();
        let builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();
        builder.finalize().unwrap();

        let reader = crate::BbfReader::open(temp_output.path()).unwrap();
        assert!(reader.page_count() == 0);
        assert!(reader.asset_count() == 0);
    }

    #[test]
    fn test_builder_boundary_alignment_values() {
        let temp0 = NamedTempFile::new().unwrap();
        let result0 = BbfBuilder::new(temp0.path(), 0, 0, 0);
        assert!(result0.is_ok());

        let temp16 = NamedTempFile::new().unwrap();
        let result16 = BbfBuilder::new(temp16.path(), 16, 16, 0);
        assert!(result16.is_ok());
    }

    #[test]
    fn test_string_pool_null_termination() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image = create_test_image("png", 512);
        let mut builder = BbfBuilder::with_defaults(temp_output.path()).unwrap();

        builder.add_page(test_image.path(), 0, 0).unwrap();
        builder.add_section("Alpha", 0, None);
        builder.add_section("Beta", 0, None);
        builder.add_metadata("key1", "val1", None);
        builder.finalize().unwrap();

        let reader = crate::BbfReader::open(temp_output.path()).unwrap();
        let sections = reader.sections().unwrap();
        let s0 = reader.get_string(sections[0].section_title_offset).unwrap();
        let s1 = reader.get_string(sections[1].section_title_offset).unwrap();
        assert!(s0 == "Alpha");
        assert!(s1 == "Beta");

        let meta = reader.metadata().unwrap();
        let k = reader.get_string(meta[0].key_offset).unwrap();
        let v = reader.get_string(meta[0].value_offset).unwrap();
        assert!(k == "key1");
        assert!(v == "val1");
    }

    #[test]
    fn test_petrification_flag_preserved() {
        let temp_output = NamedTempFile::new().unwrap();
        let test_image = create_test_image("png", 256);
        let mut builder =
            BbfBuilder::new(temp_output.path(), 12, 16, BBF_PETRIFICATION_FLAG).unwrap();

        builder.add_page(test_image.path(), 0, 0).unwrap();
        builder.finalize().unwrap();

        let reader = crate::BbfReader::open(temp_output.path()).unwrap();
        let header = reader.header();
        assert!(header.flags & BBF_PETRIFICATION_FLAG != 0);
    }
}
