use std::path::PathBuf;

fn main() {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR missing"));
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
    let assets_dir = manifest_dir.join("assets");
    let _ = std::fs::create_dir_all(&assets_dir);

    let sizes = [16u32, 32, 48, 256];
    let dib_frames: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|&sz| (sz, render_icon_dib(sz)))
        .collect();

    // Write standard .ico file in assets/app.ico
    let ico_bytes = build_ico_file(&dib_frames);
    let _ = std::fs::write(assets_dir.join("app.ico"), &ico_bytes);

    // Compile Windows .res resource (RT_ICON + RT_GROUP_ICON ID 1) directly for MSVC link.exe
    let res_bytes = build_win32_res(&dib_frames);
    let res_path = out_dir.join("app_icon.res");
    std::fs::write(&res_path, &res_bytes).expect("failed to write app_icon.res");

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
    println!("cargo:rerun-if-changed=build.rs");
}

fn render_icon_dib(size: u32) -> Vec<u8> {
    let n = size as usize;
    let s = size as f32;
    let mut xor_bgra = vec![0u8; n * n * 4];

    // Precompute polyline points for crisp telemetry heartbeat waveform
    let pulse_pts: [(f32, f32); 7] = [
        (0.16, 0.56),
        (0.32, 0.56),
        (0.41, 0.30),
        (0.50, 0.74),
        (0.60, 0.24),
        (0.69, 0.56),
        (0.84, 0.56),
    ];

    for py in 0..n {
        for px in 0..n {
            let u = (px as f32 + 0.5) / s;
            let v = (py as f32 + 0.5) / s;

            // Signed distance to rounded squircle centered at (0.5, 0.5)
            let half = 0.44f32;
            let radius = 0.14f32;
            let dx = (u - 0.5).abs() - (half - radius);
            let dy = (v - 0.5).abs() - (half - radius);
            let sdf = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;

            let aa = (1.5 / s).max(0.01);
            let shape_alpha = ((aa - sdf) / (2.0 * aa)).clamp(0.0, 1.0);
            if shape_alpha <= 0.001 {
                continue;
            }

            // Deep sapphire -> cyan-indigo background gradient
            let diag = ((u + v) * 0.5).clamp(0.0, 1.0);
            let mut r = 8.0 + 10.0 * diag;
            let mut g = 22.0 + 46.0 * (1.0 - diag * 0.4);
            let mut b = 46.0 + 96.0 * (1.0 - diag * 0.2);

            // Soft cyan ambient orb in top-left and violet orb in bottom-right
            let d_orb1 = ((u - 0.26).powi(2) + (v - 0.26).powi(2)).sqrt();
            if d_orb1 < 0.48 {
                let w = ((1.0 - d_orb1 / 0.48).powf(1.8)) * 0.55;
                r = r * (1.0 - w) + 14.0 * w;
                g = g * (1.0 - w) + 165.0 * w;
                b = b * (1.0 - w) + 233.0 * w;
            }
            let d_orb2 = ((u - 0.78).powi(2) + (v - 0.78).powi(2)).sqrt();
            if d_orb2 < 0.45 {
                let w = ((1.0 - d_orb2 / 0.45).powf(1.8)) * 0.45;
                r = r * (1.0 - w) + 139.0 * w;
                g = g * (1.0 - w) + 92.0 * w;
                b = b * (1.0 - w) + 246.0 * w;
            }

            // Glass rim border highlight
            let rim_width = (2.2 / s).max(0.025);
            if sdf > -rim_width {
                let rim_t = ((sdf + rim_width) / rim_width).clamp(0.0, 1.0);
                let rim_r = 125.0 * (1.0 - diag) + 167.0 * diag;
                let rim_g = 211.0 * (1.0 - diag) + 139.0 * diag;
                let rim_b = 252.0;
                let rw = rim_t * 0.85;
                r = r * (1.0 - rw) + rim_r * rw;
                g = g * (1.0 - rw) + rim_g * rw;
                b = b * (1.0 - rw) + rim_b * rw;
            }

            // Distance to telemetry pulse polyline
            let mut min_dist = 10.0f32;
            for seg in pulse_pts.windows(2) {
                let d = dist_to_segment(u, v, seg[0].0, seg[0].1, seg[1].0, seg[1].1);
                if d < min_dist {
                    min_dist = d;
                }
            }

            // Soft glow + sharp core stroke
            let glow_r = (5.0 / s).max(0.06);
            if min_dist < glow_r {
                let gw = ((1.0 - min_dist / glow_r).powf(2.0)) * 0.55;
                r = r * (1.0 - gw) + 56.0 * gw;
                g = g * (1.0 - gw) + 225.0 * gw;
                b = b * (1.0 - gw) + 248.0 * gw;
            }
            let stroke_r = (1.6 / s).max(0.032);
            if min_dist < stroke_r + aa {
                let sw = ((stroke_r + aa - min_dist) / (2.0 * aa)).clamp(0.0, 1.0);
                let core_r = 224.0 * (1.0 - u) + 110.0 * u;
                let core_g = 247.0;
                let core_b = 255.0 * (1.0 - u) + 210.0 * u;
                r = r * (1.0 - sw) + core_r * sw;
                g = g * (1.0 - sw) + core_g * sw;
                b = b * (1.0 - sw) + core_b * sw;
            }

            // ICO DIB stores rows bottom-to-top in BGRA
            let row = n - 1 - py;
            let idx = (row * n + px) * 4;
            xor_bgra[idx] = b.clamp(0.0, 255.0) as u8;
            xor_bgra[idx + 1] = g.clamp(0.0, 255.0) as u8;
            xor_bgra[idx + 2] = r.clamp(0.0, 255.0) as u8;
            xor_bgra[idx + 3] = (shape_alpha * 255.0).clamp(0.0, 255.0) as u8;
        }
    }

    // 1-bit AND mask (row-padded to 4-byte multiple, bottom-to-top)
    let and_stride = ((n + 31) / 32) * 4;
    let and_mask = vec![0u8; and_stride * n];

    let mut dib = Vec::with_capacity(40 + xor_bgra.len() + and_mask.len());
    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(xor_bgra.len() as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&xor_bgra);
    dib.extend_from_slice(&and_mask);
    dib
}

fn dist_to_segment(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return (px - x1).hypot(py - y1);
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len2).clamp(0.0, 1.0);
    (px - (x1 + t * dx)).hypot(py - (y1 + t * dy))
}

fn build_ico_file(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    // ICONDIR (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());

    let mut offset = 6 + frames.len() * 16;
    for &(sz, ref dib) in frames {
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        out.push(dim); // bWidth
        out.push(dim); // bHeight
        out.push(0); // bColorCount
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&(dib.len() as u32).to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&(offset as u32).to_le_bytes()); // dwImageOffset
        offset += dib.len();
    }
    for (_, dib) in frames {
        out.extend_from_slice(dib);
    }
    out
}

fn build_win32_res(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut res = Vec::new();
    // Standard 32-byte Win32 .res empty header record
    push_res_record(&mut res, 0, 0, 0, 0, &[]);

    // Each RT_ICON (type = 3), ID = 1..=N
    for (idx, (_, dib)) in frames.iter().enumerate() {
        let icon_id = (idx + 1) as u16;
        push_res_record(&mut res, 3, icon_id, 0x1010, 0x0409, dib);
    }

    // RT_GROUP_ICON (type = 14), ID = 1
    let mut grp = Vec::new();
    grp.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (ICO)
    grp.extend_from_slice(&(frames.len() as u16).to_le_bytes()); // idCount
    for (idx, &(sz, ref dib)) in frames.iter().enumerate() {
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        grp.push(dim); // bWidth
        grp.push(dim); // bHeight
        grp.push(0); // bColorCount
        grp.push(0); // bReserved
        grp.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        grp.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        grp.extend_from_slice(&(dib.len() as u32).to_le_bytes()); // dwBytesInRes
        grp.extend_from_slice(&((idx + 1) as u16).to_le_bytes()); // nID
    }
    push_res_record(&mut res, 14, 1, 0x1030, 0x0409, &grp);

    // RT_VERSION (type = 16), ID = 1 -> sets friendly "PC Resource Monitor" name in Task Manager
    let ver = build_version_info_res();
    push_res_record(&mut res, 16, 1, 0x0030, 0x0409, &ver);

    res
}

fn build_version_info_res() -> Vec<u8> {
    let mut fixed = Vec::with_capacity(52);
    fixed.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // dwSignature
    fixed.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwStrucVersion
    fixed.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwFileVersionMS (1.0)
    fixed.extend_from_slice(&0x0000_0000u32.to_le_bytes()); // dwFileVersionLS (0.0)
    fixed.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwProductVersionMS (1.0)
    fixed.extend_from_slice(&0x0000_0000u32.to_le_bytes()); // dwProductVersionLS (0.0)
    fixed.extend_from_slice(&0x0000_003Fu32.to_le_bytes()); // dwFileFlagsMask
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags
    fixed.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // dwFileOS (VOS_NT_WINDOWS32)
    fixed.extend_from_slice(&0x0000_0001u32.to_le_bytes()); // dwFileType (VFT_APP)
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    fixed.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS

    let strings = [
        ("FileDescription", "PC Resource Monitor"),
        ("ProductName", "PC Resource Monitor"),
        ("FileVersion", "1.0.0.0"),
        ("ProductVersion", "1.0.0.0"),
        ("OriginalFilename", "hwmon-app.exe"),
        ("InternalName", "PC Resource Monitor"),
    ];

    let string_table = build_ver_node("040904B0", 1, &[], |buf| {
        for (k, v) in &strings {
            let mut val_w = Vec::new();
            push_utf16z(&mut val_w, v);
            let val_chars = (val_w.len() / 2) as u16;
            let node = build_ver_node_with_val_len(k, 1, val_chars, &val_w, |_| {});
            align4(buf);
            buf.extend_from_slice(&node);
        }
    });

    let string_file_info = build_ver_node("StringFileInfo", 1, &[], |buf| {
        align4(buf);
        buf.extend_from_slice(&string_table);
    });

    // VarFileInfo -> Translation (0x0409 = English US, 0x04B0 = Unicode 1200)
    let trans_val: [u8; 4] = [0x09, 0x04, 0xB0, 0x04];
    let var_node = build_ver_node_with_val_len("Translation", 0, 4, &trans_val, |_| {});
    let var_file_info = build_ver_node("VarFileInfo", 1, &[], |buf| {
        align4(buf);
        buf.extend_from_slice(&var_node);
    });

    build_ver_node_with_val_len("VS_VERSION_INFO", 0, fixed.len() as u16, &fixed, |buf| {
        align4(buf);
        buf.extend_from_slice(&string_file_info);
        align4(buf);
        buf.extend_from_slice(&var_file_info);
    })
}

fn build_ver_node(
    key: &str,
    w_type: u16,
    value: &[u8],
    write_children: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    build_ver_node_with_val_len(key, w_type, value.len() as u16, value, write_children)
}

fn build_ver_node_with_val_len(
    key: &str,
    w_type: u16,
    w_value_len: u16,
    value: &[u8],
    write_children: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    out.extend_from_slice(&w_value_len.to_le_bytes());
    out.extend_from_slice(&w_type.to_le_bytes());
    push_utf16z(&mut out, key);
    align4(&mut out);
    if !value.is_empty() {
        out.extend_from_slice(value);
    }
    write_children(&mut out);
    let len = out.len() as u16;
    out[0..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn push_utf16z(out: &mut Vec<u8>, s: &str) {
    for ch in s.encode_utf16() {
        out.extend_from_slice(&ch.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
}

fn align4(out: &mut Vec<u8>) {
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn push_res_record(out: &mut Vec<u8>, res_type: u16, res_id: u16, mem_flags: u16, lang: u16, data: &[u8]) {
    let header_size: u32 = if res_type == 0 && res_id == 0 { 32 } else { 32 };
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&header_size.to_le_bytes()); // HeaderSize
    if res_type == 0 && res_id == 0 {
        // 32-byte null header: Type = 0xFFFF 0x0000, Name = 0xFFFF 0x0000
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
    } else {
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&res_type.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&res_id.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&mem_flags.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&lang.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

