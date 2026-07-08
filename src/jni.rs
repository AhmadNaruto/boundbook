use {
    crate::{BbfBuilder, BbfReader, CompressionOptions, ImageProcessingOptions, OutputFormat},
    jni::{
        errors::Result as JniResult,
        objects::{JClass, JObject, JString},
        sys::{jboolean, jbyteArray, jint, jlong, jobject, jobjectArray},
        JNIEnv,
    },
    std::path::Path,
};

// Helper function to throw an IOException in Java/Kotlin
fn throw_io_exception(env: &mut JNIEnv, err_msg: &str) {
    let _ = env.throw_new("java/io/IOException", err_msg);
}

// Convert a Rust BbfSummary to a Java io.github.libbbf.BbfSummary object
fn create_java_summary<'local>(
    env: &mut JNIEnv<'local>,
    summary: &crate::BbfSummary,
) -> JniResult<JObject<'local>> {
    let file_path_j = env.new_string(&summary.file_path)?;

    let title_j = match &summary.title {
        Some(t) => env.new_string(t)?.into(),
        None => JObject::null(),
    };

    let author_j = match &summary.author {
        Some(a) => env.new_string(a)?.into(),
        None => JObject::null(),
    };

    let class = env.find_class("io/github/libbbf/BbfSummary")?;
    env.new_object(
        class,
        "(Ljava/lang/String;JJLjava/lang/String;Ljava/lang/String;)V",
        &[
            (&file_path_j).into(),
            (summary.page_count as jlong).into(),
            (summary.section_count as jlong).into(),
            (&title_j).into(),
            (&author_j).into(),
        ],
    )
}

// Helper to convert JString to Rust String
fn jstring_to_rust(env: &mut JNIEnv, jstr: JString) -> Result<String, String> {
    env.get_string(&jstr)
        .map(|s| s.into())
        .map_err(|e| format!("Failed to read string from JVM: {}", e))
}

// ==========================================
// BbfReader JNI Implementations
// ==========================================

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_open<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) -> jobject {
    let path_str = match jstring_to_rust(&mut env, path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return JObject::null().into_raw();
        }
    };

    match BbfReader::open(Path::new(&path_str)) {
        Ok(reader) => {
            // Box the reader and cast the raw pointer to jlong (handle)
            let handle = Box::into_raw(Box::new(reader)) as jlong;

            // Instantiate BbfReader class using constructor: BbfReader(long handle)
            let reader_class = match env.find_class("io/github/libbbf/BbfReader") {
                Ok(c) => c,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to find BbfReader class: {}", e));
                    return JObject::null().into_raw();
                }
            };

            let java_reader = env.new_object(reader_class, "(J)V", &[handle.into()]);
            match java_reader {
                Ok(obj) => obj.into_raw(),
                Err(e) => {
                    // Clean up boxed reader to prevent memory leak
                    let _ = unsafe { Box::from_raw(handle as *mut BbfReader) };
                    throw_io_exception(&mut env, &format!("Failed to instantiate BbfReader: {}", e));
                    JObject::null().into_raw()
                }
            }
        }
        Err(err) => {
            throw_io_exception(&mut env, &err.to_string());
            JObject::null().into_raw()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_summarize<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) -> jobject {
    let path_str = match jstring_to_rust(&mut env, path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return JObject::null().into_raw();
        }
    };

    match BbfReader::summarize(Path::new(&path_str)) {
        Ok(summary) => match create_java_summary(&mut env, &summary) {
            Ok(obj) => obj.into_raw(),
            Err(e) => {
                throw_io_exception(&mut env, &format!("Failed to create Java summary: {}", e));
                JObject::null().into_raw()
            }
        },
        Err(err) => {
            throw_io_exception(&mut env, &err.to_string());
            JObject::null().into_raw()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_scanDirectory<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    dir_path: JString<'local>,
) -> jobjectArray {
    let dir_str = match jstring_to_rust(&mut env, dir_path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return std::ptr::null_mut();
        }
    };

    match BbfReader::scan_directory(Path::new(&dir_str)) {
        Ok(summaries) => {
            let summary_class = match env.find_class("io/github/libbbf/BbfSummary") {
                Ok(c) => c,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to find BbfSummary class: {}", e));
                    return std::ptr::null_mut();
                }
            };

            let array = env.new_object_array(summaries.len() as jint, &summary_class, JObject::null());
            let array = match array {
                Ok(arr) => arr,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to create object array: {}", e));
                    return std::ptr::null_mut();
                }
            };

            for (idx, summary) in summaries.iter().enumerate() {
                match create_java_summary(&mut env, summary) {
                    Ok(obj) => {
                        let _ = env.set_object_array_element(&array, idx as jint, &obj);
                    }
                    Err(e) => {
                        throw_io_exception(&mut env, &format!("Failed to set array element: {}", e));
                        return std::ptr::null_mut();
                    }
                }
            }

            array.into_raw()
        }
        Err(err) => {
            throw_io_exception(&mut env, &err.to_string());
            std::ptr::null_mut()
        }
    }
}

// Macro helper to fetch a reader pointer safely from JVM jlong handle
macro_rules! get_reader {
    ($env:expr, $handle:expr) => {
        if $handle == 0 {
            throw_io_exception($env, "Null native BbfReader pointer handle");
            return Default::default();
        } else {
            unsafe { &mut *($handle as *mut BbfReader) }
        }
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_pageCount(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) -> jlong {
    let reader = get_reader!(&mut env, native_handle);
    reader.page_count() as jlong
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_assetCount(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) -> jlong {
    let reader = get_reader!(&mut env, native_handle);
    reader.asset_count() as jlong
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_verifyIntegrity(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) -> jboolean {
    let reader = get_reader!(&mut env, native_handle);
    match reader.verify_integrity() {
        Ok(valid) => valid as jboolean,
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            false as jboolean
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_verifyAsset(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    index: jlong,
) -> jboolean {
    let reader = get_reader!(&mut env, native_handle);
    match reader.verify_asset(index as usize) {
        Ok(valid) => valid as jboolean,
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            false as jboolean
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_getAssetData<'local>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    native_handle: jlong,
    index: jlong,
) -> jbyteArray {
    let reader = get_reader!(&mut env, native_handle);
    let assets = match reader.assets() {
        Ok(a) => a,
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            return std::ptr::null_mut();
        }
    };

    if index < 0 || (index as usize) >= assets.len() {
        throw_io_exception(&mut env, &format!("Asset index {} out of bounds", index));
        return std::ptr::null_mut();
    }

    match reader.get_asset_data(&assets[index as usize]) {
        Ok(data) => {
            let array = env.new_byte_array(data.len() as jint);
            let array = match array {
                Ok(arr) => arr,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to allocate byte array: {}", e));
                    return std::ptr::null_mut();
                }
            };

            // Cast raw i8 array slice to JVM array
            let raw_data = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const i8, data.len()) };
            if let Err(e) = env.set_byte_array_region(&array, 0, raw_data) {
                throw_io_exception(&mut env, &format!("Failed to copy bytes to JVM: {}", e));
                return std::ptr::null_mut();
            }

            array.into_raw()
        }
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_getMetadata<'local>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    native_handle: jlong,
) -> jobjectArray {
    let reader = get_reader!(&mut env, native_handle);
    let metadata_class = match env.find_class("io/github/libbbf/BbfMetadataEntry") {
        Ok(c) => c,
        Err(e) => {
            throw_io_exception(&mut env, &format!("Failed to find BbfMetadataEntry class: {}", e));
            return std::ptr::null_mut();
        }
    };

    let meta_list = match reader.metadata() {
        Ok(m) => m,
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            return std::ptr::null_mut();
        }
    };

    let array = env.new_object_array(meta_list.len() as jint, &metadata_class, JObject::null());
    let array = match array {
        Ok(arr) => arr,
        Err(e) => {
            throw_io_exception(&mut env, &format!("Failed to allocate object array: {}", e));
            return std::ptr::null_mut();
        }
    };

    for (idx, m) in meta_list.iter().enumerate() {
        let key = reader.get_string(m.key_offset).ok();
        let val = reader.get_string(m.value_offset).ok();
        let parent = if m.parent_offset != u64::MAX {
            reader.get_string(m.parent_offset).ok()
        } else {
            None
        };

        if let (Some(k), Some(v)) = (key, val) {
            let key_j = env.new_string(k);
            let val_j = env.new_string(v);
            let parent_j = match parent {
                Some(p) => env.new_string(p).ok().map(|s| s.into()),
                None => Some(JObject::null()),
            };

            if let (Ok(kj), Ok(vj), Some(pj)) = (key_j, val_j, parent_j) {
                let java_entry = env.new_object(
                    &metadata_class,
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                    &[(&kj).into(), (&vj).into(), (&pj).into()],
                );

                if let Ok(entry) = java_entry {
                    let _ = env.set_object_array_element(&array, idx as jint, &entry);
                }
            }
        }
    }

    array.into_raw()
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfReader_freeReader(
    _env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) {
    if native_handle != 0 {
        let _ = unsafe { Box::from_raw(native_handle as *mut BbfReader) };
    }
}

// ==========================================
// BbfBuilder JNI Implementations
// ==========================================

macro_rules! get_builder {
    ($env:expr, $handle:expr) => {
        if $handle == 0 {
            throw_io_exception($env, "Null native BbfBuilder pointer handle");
            return Default::default();
        } else {
            unsafe { &mut *($handle as *mut BbfBuilder) }
        }
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_withDefaults<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) -> jobject {
    let path_str = match jstring_to_rust(&mut env, path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return JObject::null().into_raw();
        }
    };

    match BbfBuilder::with_defaults(Path::new(&path_str)) {
        Ok(builder) => {
            let handle = Box::into_raw(Box::new(builder)) as jlong;
            let builder_class = match env.find_class("io/github/libbbf/BbfBuilder") {
                Ok(c) => c,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to find BbfBuilder class: {}", e));
                    return JObject::null().into_raw();
                }
            };

            let java_builder = env.new_object(builder_class, "(J)V", &[handle.into()]);
            match java_builder {
                Ok(obj) => obj.into_raw(),
                Err(e) => {
                    let _ = unsafe { Box::from_raw(handle as *mut BbfBuilder) };
                    throw_io_exception(&mut env, &format!("Failed to instantiate BbfBuilder: {}", e));
                    JObject::null().into_raw()
                }
            }
        }
        Err(err) => {
            throw_io_exception(&mut env, &err.to_string());
            JObject::null().into_raw()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_openAppend<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) -> jobject {
    let path_str = match jstring_to_rust(&mut env, path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return JObject::null().into_raw();
        }
    };

    match BbfBuilder::open_append(Path::new(&path_str)) {
        Ok(builder) => {
            let handle = Box::into_raw(Box::new(builder)) as jlong;
            let builder_class = match env.find_class("io/github/libbbf/BbfBuilder") {
                Ok(c) => c,
                Err(e) => {
                    throw_io_exception(&mut env, &format!("Failed to find BbfBuilder class: {}", e));
                    return JObject::null().into_raw();
                }
            };

            let java_builder = env.new_object(builder_class, "(J)V", &[handle.into()]);
            match java_builder {
                Ok(obj) => obj.into_raw(),
                Err(e) => {
                    let _ = unsafe { Box::from_raw(handle as *mut BbfBuilder) };
                    throw_io_exception(&mut env, &format!("Failed to instantiate BbfBuilder: {}", e));
                    JObject::null().into_raw()
                }
            }
        }
        Err(err) => {
            throw_io_exception(&mut env, &err.to_string());
            JObject::null().into_raw()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_pack(
    mut env: JNIEnv,
    _class: JClass,
    input_path: JString,
    output_path: JString,
) {
    let in_str = match jstring_to_rust(&mut env, input_path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    let out_str = match jstring_to_rust(&mut env, output_path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    if let Err(e) = BbfBuilder::pack(Path::new(&in_str), Path::new(&out_str)) {
        throw_io_exception(&mut env, &e.to_string());
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_addPage(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    image_path: JString,
    page_flags: jint,
    asset_flags: jint,
) {
    let builder = get_builder!(&mut env, native_handle);
    let path_str = match jstring_to_rust(&mut env, image_path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    if let Err(e) = builder.add_page(Path::new(&path_str), page_flags as u32, asset_flags as u32) {
        throw_io_exception(&mut env, &e.to_string());
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_addPageProcessed(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    image_path: JString,
    page_flags: jint,
    asset_flags: jint,
    target_width: JObject,       // Integer? in Kotlin
    compression_format: JString, // String? in Kotlin
    compression_quality: jint,
) {
    let builder = get_builder!(&mut env, native_handle);
    let path_str = match jstring_to_rust(&mut env, image_path) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    // Extract target_width Option
    let t_width = if !target_width.is_null() {
        let width_val = env.call_method(&target_width, "intValue", "()I", &[]);
        match width_val {
            Ok(val) => Some(val.i().unwrap_or(0) as u32),
            Err(_) => None,
        }
    } else {
        None
    };

    // Extract compression Format
    let comp_options = if !compression_format.is_null() {
        let format_str = match jstring_to_rust(&mut env, compression_format) {
            Ok(s) => s,
            Err(_) => "".to_string(),
        };

        let format = match format_str.to_lowercase().as_str() {
            "jpeg" | "jpg" => Some(OutputFormat::Jpeg),
            "webp" => Some(OutputFormat::Webp),
            "png" => Some(OutputFormat::Png),
            _ => None,
        };

        format.map(|fmt| CompressionOptions {
            format: fmt,
            quality: compression_quality as u8,
        })
    } else {
        None
    };

    let options = ImageProcessingOptions {
        target_width: t_width,
        compression: comp_options,
    };

    if let Err(e) = builder.add_page_processed(Path::new(&path_str), page_flags as u32, asset_flags as u32, &options) {
        throw_io_exception(&mut env, &e.to_string());
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_addSection(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    title: JString,
    flags: jint,
    parent_title: JString,
) {
    let builder = get_builder!(&mut env, native_handle);
    let title_str = match jstring_to_rust(&mut env, title) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    let parent_str = if !parent_title.is_null() {
        jstring_to_rust(&mut env, parent_title).ok()
    } else {
        None
    };

    builder.add_section(&title_str, flags as u64, parent_str.as_deref());
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_addMetadata(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    key: JString,
    value: JString,
    parent_title: JString,
) {
    let builder = get_builder!(&mut env, native_handle);
    let key_str = match jstring_to_rust(&mut env, key) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    let val_str = match jstring_to_rust(&mut env, value) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return;
        }
    };

    let parent_str = if !parent_title.is_null() {
        jstring_to_rust(&mut env, parent_title).ok()
    } else {
        None
    };

    builder.add_metadata(&key_str, &val_str, parent_str.as_deref());
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_removeSection(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
    title: JString,
) -> jboolean {
    let builder = get_builder!(&mut env, native_handle);
    let title_str = match jstring_to_rust(&mut env, title) {
        Ok(s) => s,
        Err(e) => {
            throw_io_exception(&mut env, &e);
            return false as jboolean;
        }
    };

    match builder.remove_section(&title_str) {
        Ok(removed) => removed as jboolean,
        Err(e) => {
            throw_io_exception(&mut env, &e.to_string());
            false as jboolean
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_finalizeBuilder(
    mut env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) {
    if native_handle == 0 {
        throw_io_exception(&mut env, "Null native BbfBuilder pointer handle");
        return;
    }
    let builder = unsafe { Box::from_raw(native_handle as *mut BbfBuilder) };
    if let Err(e) = builder.finalize() {
        throw_io_exception(&mut env, &e.to_string());
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_libbbf_BbfBuilder_freeBuilder(
    _env: JNIEnv,
    _this: JObject,
    native_handle: jlong,
) {
    if native_handle != 0 {
        let _ = unsafe { Box::from_raw(native_handle as *mut BbfBuilder) };
    }
}
