use crate::catalog::WeatherEffectKind;

/// Exact 24x24 vector SVG path data ported from FlashTest ThemeVectorIcons.cs.
pub mod paths {
    pub const COLLAPSE_ARROW: &str = "M 15,6 L 9,12 L 15,18";
    pub const MENU_LINES: &str = "M 4,7 H 20 M 4,12 H 20 M 4,17 H 20";
    pub const DIAGNOSTICS: &str = "M 10.5,4 A 6.5,6.5 0 1 0 10.5,17 A 6.5,6.5 0 1 0 10.5,4 M 15.5,15.5 L 20.5,20.5";
    pub const DOWNLOADS: &str = "M 12,3 A 9,9 0 1 0 12,21 A 9,9 0 1 0 12,3 M 3.5,12 H 20.5 M 12,3 C 15.2,6.2 15.2,17.8 12,21 M 12,3 C 8.8,6.2 8.8,17.8 12,21";
    pub const PALETTE: &str = "M 12,3 C 6.8,3 3,6.9 3,11.6 C 3,14.8 5.4,16.8 8.2,16.8 C 9.4,16.8 10.1,17.6 10.1,18.6 C 10.1,20 11.2,21 12.6,21 C 17.5,21 21,17 21,11.9 C 21,6.9 16.9,3 12,3 Z M 7.5,10 A 1,1 0 1 0 7.5,10.01 M 11,7.5 A 1,1 0 1 0 11,7.51 M 15.5,9 A 1,1 0 1 0 15.5,9.01";
    pub const THERMOMETER: &str = "M 14,14.76 V 5 A 2,2 0 0 0 10,5 V 14.76 A 4,4 0 1 0 14,14.76 Z M 12,11 V 16";
    pub const MOON: &str = "M 20,14.2 A 8,8 0 0 1 9.8,4 A 8,8 0 1 0 20,14.2 Z";
    pub const SUN: &str = "M 12,7.5 A 4.5,4.5 0 1 0 12,16.5 A 4.5,4.5 0 1 0 12,7.5 M 12,2.5 V 4.5 M 12,19.5 V 21.5 M 5.3,5.3 L 6.7,6.7 M 17.3,17.3 L 18.7,18.7 M 2.5,12 H 4.5 M 19.5,12 H 21.5 M 5.3,18.7 L 6.7,17.3 M 17.3,6.7 L 18.7,5.3";
    pub const GRID_ALL: &str = "M 4,4 H 10 V 10 H 4 Z M 14,4 H 20 V 10 H 14 Z M 4,14 H 10 V 20 H 4 Z M 14,14 H 20 V 20 H 14 Z";
    pub const CRYSTAL: &str = "M 12,2.5 L 20.5,9 L 12,21.5 L 3.5,9 Z M 3.5,9 H 20.5";
    pub const SNOWFLAKE: &str = "M 12,2.5 V 21.5 M 3.8,7.2 L 20.2,16.8 M 20.2,7.2 L 3.8,16.8 M 9.5,5 L 12,7.5 L 14.5,5 M 9.5,19 L 12,16.5 L 14.5,19";
    pub const RAIN: &str = "M 6.5,13.5 H 17.5 A 3.5,3.5 0 0 0 18,6.6 A 4.8,4.8 0 0 0 8.8,5.4 A 3.8,3.8 0 0 0 6.5,13.5 Z M 8,17 L 6.8,20.5 M 12.2,17 L 11,20.5 M 16.4,17 L 15.2,20.5";
    pub const LEAF: &str = "M 19,5 C 11.5,5 6.5,9.5 6.5,17 C 14,17 19,12.5 19,5 Z M 6.5,17 L 4.2,20.2 M 6.5,17 C 10.5,13 14.5,9 19,5";
    pub const SPARKLES: &str = "M 11,3 L 12.8,8.2 L 18,10 L 12.8,11.8 L 11,17 L 9.2,11.8 L 4,10 L 9.2,8.2 Z M 18.5,15 L 19.4,17.6 L 22,18.5 L 19.4,19.4 L 18.5,22 L 17.6,19.4 L 15,18.5 L 17.6,17.6 Z";
    pub const BOLT: &str = "M 13,2.5 L 5,13.5 H 11.5 L 10.5,21.5 L 19,10.5 H 12.5 Z";
    pub const COSMOS: &str = "M 12,7.2 A 4.8,4.8 0 1 0 12,16.8 A 4.8,4.8 0 1 0 12,7.2 M 3,15 C 7.5,11 16.5,11 21,9 M 18.5,4.5 V 6.5 M 17.5,5.5 H 19.5";
    pub const WAVES: &str = "M 3,9.5 C 6,7 9,12 12,9.5 C 15,7 18,12 21,9.5 M 3,15 C 6,12.5 9,17.5 12,15 C 15,12.5 18,17.5 21,15";
    pub const FLAME: &str = "M 12.5,3 C 12.5,3 18,7.8 18,13.5 A 6,6 0 0 1 6,13.5 C 6,10.6 7.8,8.4 9.2,7.2 C 9.2,9.4 10.4,10.5 11.4,10.5 C 12.6,10.5 12.5,7.2 12.5,3 Z";
    pub const FIREPLACE: &str = "M 4,20 H 20 M 6,20 V 11 A 6,6 0 0 1 18,11 V 20 M 12.2,9 C 12.2,9 15.2,12 15.2,15 A 3.2,3.2 0 0 1 8.8,15 C 8.8,13 10.4,11 12.2,9 Z";
    pub const FISH: &str = "M 3.5,12 C 7,7.5 13,7.5 16.5,12 C 13,16.5 7,16.5 3.5,12 Z M 16.5,12 L 20.5,8.5 V 15.5 Z M 7.2,11.2 A 0.7,0.7 0 1 0 7.2,11.21";
    pub const BONSAI: &str = "M 6,19 H 18 L 16.8,21 H 7.2 Z M 12,19 C 12,15 10,13 12,10.5 M 6.5,10.5 A 3.4,2.8 0 1 1 11,7 A 3.8,3.2 0 1 1 17.5,10.8 A 2.8,2.4 0 1 1 6.5,10.5 Z";
    pub const TRANSLATE: &str = "M 3,6 H 13 M 8,4 V 6 C 8,9.8 5.8,12.5 3.5,14 M 5,9 C 6,10.8 8,12.5 10.5,13.6 M 13.5,20 L 17,11 L 20.5,20 M 14.7,17.2 H 19.3";
    pub const CHART_LINE: &str = "M 3,19 H 21 M 5,15 L 10,10 L 14,13 L 20,6";
    pub const PERIPHERALS: &str = "M 7,8 H 17 V 14 A 5,5 0 0 1 7,14 Z M 9.5,3 V 8 M 14.5,3 V 8 M 12,19 V 22";
    pub const MOUSE: &str = "M 12,3 C 8.5,3 6,5.5 6,9 V 15 A 6,6 0 0 0 18,15 V 9 C 18,5.5 15.5,3 12,3 Z M 12,6.5 V 10.5";
    pub const KEYBOARD: &str = "M 3,6.5 H 21 V 17.5 H 3 Z M 6,10 H 8 M 10.5,10 H 13.5 M 16,10 H 18 M 7.5,14 H 16.5";
    pub const HEADPHONES: &str = "M 4.5,14 V 11.5 A 7.5,7.5 0 0 1 19.5,11.5 V 14 M 4,13 H 7.5 V 19.5 H 4 Z M 16.5,13 H 20 V 19.5 H 16.5 Z";
    pub const MICROPHONE: &str = "M 12,3 A 3,3 0 0 0 9,6 V 11 A 3,3 0 0 0 15,11 V 6 A 3,3 0 0 0 12,3 Z M 6.5,11 A 5.5,5.5 0 0 0 17.5,11 M 12,16.5 V 20.5 M 8.5,20.5 H 15.5";
    pub const BLUETOOTH: &str = "M 11.5,3 V 21 L 17,16.5 L 7.5,8.5 M 11.5,3 L 17,7.5 L 7.5,15.5";
    pub const USB_CABLE: &str = "M 12,3 V 17.5 M 9,6 L 12,3 L 15,6 M 12,17.5 A 2,2 0 1 0 12,21.5 A 2,2 0 1 0 12,17.5";
    pub const RADIO_WAVE: &str = "M 12,16.5 A 1.5,1.5 0 1 0 12,19.5 A 1.5,1.5 0 1 0 12,16.5 M 8.2,13.5 A 5.5,5.5 0 0 1 15.8,13.5 M 5,10 A 10,10 0 0 1 19,10";
    pub const BATTERY_SMALL: &str = "M 4,7 H 18 V 17 H 4 Z M 18,10 H 20 V 14 H 18";
}

pub const fn weather_icon_path(kind: WeatherEffectKind) -> &'static str {
    match kind {
        WeatherEffectKind::None => paths::CRYSTAL,
        WeatherEffectKind::Snow => paths::SNOWFLAKE,
        WeatherEffectKind::RainAndPetals => paths::RAIN,
        WeatherEffectKind::SunMotes => paths::SUN,
        WeatherEffectKind::AutumnLeaves => paths::LEAF,
        WeatherEffectKind::AuroraStars => paths::SPARKLES,
        WeatherEffectKind::NeonSparks => paths::BOLT,
        WeatherEffectKind::CosmicStars => paths::COSMOS,
        WeatherEffectKind::OceanBubbles => paths::WAVES,
        WeatherEffectKind::Embers => paths::FLAME,
        WeatherEffectKind::Fireplace => paths::FIREPLACE,
        WeatherEffectKind::Aquarium => paths::FISH,
        WeatherEffectKind::Bonsai => paths::BONSAI,
    }
}

/// Decoded 2D vector command from a 24x24 SVG path string, ready for Direct2D `ID2D1GeometrySink`.
#[derive(Debug, Clone, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    ArcTo {
        rx: f32,
        ry: f32,
        x_rot: f32,
        large_arc: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

/// Parses an absolute SVG path string (`M, L, H, V, C, A, Z`) into vector commands.
pub fn parse_svg_path(d: &str) -> Vec<PathCmd> {
    let tokens = tokenize_svg(d);
    let mut cmds = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;
    let mut start_x = 0.0f32;
    let mut start_y = 0.0f32;
    let mut last_cmd = ' ';

    while i < tokens.len() {
        let cmd = if let Token::Cmd(c) = tokens[i] {
            i += 1;
            last_cmd = c;
            c
        } else {
            match last_cmd {
                'M' => 'L',
                c => c,
            }
        };

        match cmd {
            'M' => {
                if let (Some(x), Some(y)) = (next_num(&tokens, &mut i), next_num(&tokens, &mut i)) {
                    cur_x = x;
                    cur_y = y;
                    start_x = x;
                    start_y = y;
                    cmds.push(PathCmd::MoveTo(x, y));
                }
            }
            'L' => {
                if let (Some(x), Some(y)) = (next_num(&tokens, &mut i), next_num(&tokens, &mut i)) {
                    cur_x = x;
                    cur_y = y;
                    cmds.push(PathCmd::LineTo(x, y));
                }
            }
            'H' => {
                if let Some(x) = next_num(&tokens, &mut i) {
                    cur_x = x;
                    cmds.push(PathCmd::LineTo(cur_x, cur_y));
                }
            }
            'V' => {
                if let Some(y) = next_num(&tokens, &mut i) {
                    cur_y = y;
                    cmds.push(PathCmd::LineTo(cur_x, cur_y));
                }
            }
            'C' => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                ) {
                    cur_x = x;
                    cur_y = y;
                    cmds.push(PathCmd::CubicTo(x1, y1, x2, y2, x, y));
                }
            }
            'A' => {
                if let (
                    Some(rx),
                    Some(ry),
                    Some(rot),
                    Some(large),
                    Some(sweep),
                    Some(x),
                    Some(y),
                ) = (
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i),
                ) {
                    cur_x = x;
                    cur_y = y;
                    cmds.push(PathCmd::ArcTo {
                        rx,
                        ry,
                        x_rot: rot,
                        large_arc: large != 0.0,
                        sweep: sweep != 0.0,
                        x,
                        y,
                    });
                }
            }
            'Z' | 'z' => {
                cur_x = start_x;
                cur_y = start_y;
                cmds.push(PathCmd::Close);
            }
            _ => {
                i += 1;
            }
        }
    }

    cmds
}

enum Token {
    Cmd(char),
    Num(f32),
}

fn next_num(tokens: &[Token], idx: &mut usize) -> Option<f32> {
    if let Some(Token::Num(v)) = tokens.get(*idx) {
        *idx += 1;
        Some(*v)
    } else {
        None
    }
}

fn tokenize_svg(d: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() || ch == ',' {
            i += 1;
            continue;
        }
        if ch.is_ascii_alphabetic() {
            out.push(Token::Cmd(ch));
            i += 1;
            continue;
        }
        let start = i;
        if bytes[i] == b'-' || bytes[i] == b'+' {
            i += 1;
        }
        let mut seen_dot = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                i += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if let Ok(v) = d[start..i].parse::<f32>() {
            out.push(Token::Num(v));
        }
    }
    out
}

