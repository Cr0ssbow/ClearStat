#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgbColor {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ArgbColor {
    pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { a, r, g, b }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { a: 255, r, g, b }
    }

    /// Parses `#RRGGBB` or `#AARRGGBB` hex string (matching WPF ColorConverter).
    pub const fn from_hex(hex: &str) -> Self {
        let bytes = hex.as_bytes();
        let start = if !bytes.is_empty() && bytes[0] == b'#' {
            1
        } else {
            0
        };
        let len = bytes.len() - start;
        if len == 6 {
            let r = parse_hex_pair(bytes[start], bytes[start + 1]);
            let g = parse_hex_pair(bytes[start + 2], bytes[start + 3]);
            let b = parse_hex_pair(bytes[start + 4], bytes[start + 5]);
            Self { a: 255, r, g, b }
        } else if len == 8 {
            let a = parse_hex_pair(bytes[start], bytes[start + 1]);
            let r = parse_hex_pair(bytes[start + 2], bytes[start + 3]);
            let g = parse_hex_pair(bytes[start + 4], bytes[start + 5]);
            let b = parse_hex_pair(bytes[start + 6], bytes[start + 7]);
            Self { a, r, g, b }
        } else {
            panic!("Invalid hex color length");
        }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Converts to Win32 GDI `COLORREF` (`0x00BBGGRR`, ignoring alpha).
    pub const fn to_colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }

    /// Converts to normalized `(r, g, b, a)` floats in `[0.0, 1.0]` for Direct2D.
    pub fn to_d2d_rgba(self) -> (f32, f32, f32, f32) {
        (
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        )
    }

    /// Blends `fg` over `self` using straight alpha, useful for opaque GDI/Minimal Native surfaces.
    pub fn blend_over_opaque(self, fg: ArgbColor) -> ArgbColor {
        let alpha = fg.a as f32 / 255.0;
        let inv = 1.0 - alpha;
        ArgbColor::rgb(
            (fg.r as f32 * alpha + self.r as f32 * inv).round() as u8,
            (fg.g as f32 * alpha + self.g as f32 * inv).round() as u8,
            (fg.b as f32 * alpha + self.b as f32 * inv).round() as u8,
        )
    }

    pub fn to_hex_rgb(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Runtime-safe hex parser for `#RRGGBB` or `#AARRGGBB`. Returns `None` on malformed strings.
pub fn parse_hex_color(hex: &str) -> Option<ArgbColor> {
    let trimmed = hex.trim().trim_start_matches('#');
    if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if trimmed.len() == 6 {
        let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
        let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
        let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
        Some(ArgbColor::rgb(r, g, b))
    } else if trimmed.len() == 8 {
        let a = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
        let r = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
        let g = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
        let b = u8::from_str_radix(&trimmed[6..8], 16).ok()?;
        Some(ArgbColor::argb(a, r, g, b))
    } else {
        None
    }
}

/// Extracts HSL hue in `[0.0, 360.0)` from an `ArgbColor`.
pub fn rgb_to_hue(c: ArgbColor) -> f64 {
    let r = c.r as f64 / 255.0;
    let g = c.g as f64 / 255.0;
    let b = c.b as f64 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d <= 1e-6 {
        return 200.0;
    }
    let h = if (max - r).abs() < 1e-9 {
        ((g - b) / d) % 6.0
    } else if (max - g).abs() < 1e-9 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let deg = h * 60.0;
    if deg < 0.0 { deg + 360.0 } else { deg }
}

const fn parse_hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => panic!("Invalid hex digit"),
    }
}

const fn parse_hex_pair(hi: u8, lo: u8) -> u8 {
    (parse_hex_nibble(hi) << 4) | parse_hex_nibble(lo)
}

/// Converts HSL (`h` in `[0, 360)`, `s` and `l` in `[0, 1]`) to `ArgbColor`.
pub fn hsl_to_color(h: f64, s: f64, l: f64) -> ArgbColor {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;

    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    ArgbColor::rgb(
        ((r + m) * 255.0).clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).clamp(0.0, 255.0) as u8,
    )
}

