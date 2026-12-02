use crate::catalog::{ThemeSurfacePalette, WeatherEffectKind};
use crate::color::{ArgbColor, hsl_to_color};

/// Fixed particle pool size ported directly from FlashTest WeatherParticleEngine.cs.
pub const PARTICLE_POOL_SIZE: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleShape {
    Circle,
    Oval,
    RoundedRect,
    Leaf,
    Flame,
    FishRight,
    FishLeft,
}

#[derive(Debug, Clone, Copy)]
pub struct Particle {
    pub shape: ParticleShape,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub vx: f32,
    pub vy: f32,
    pub sway_freq: f32,
    pub sway_amp: f32,
    pub spin: f32,
    pub angle: f32,
    pub base_opacity: f32,
    pub current_opacity: f32,
    pub pulse_speed: f32,
    pub phase: f32,
    pub fill: ArgbColor,
    pub stroke: Option<ArgbColor>,
    pub stroke_width: f32,
}

/// Deterministic lightweight PRNG (xorshift64*) seeded with 2026 to avoid external crate overhead.
struct FastRng(u64);

impl FastRng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn choose<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % slice.len();
        &slice[idx]
    }
}

/// Pre-allocated fixed pool of <= 40 vector particles (zero per-frame heap allocations).
pub struct WeatherSimulation {
    particles: Vec<Particle>,
    effect: WeatherEffectKind,
    is_light: bool,
    enabled: bool,
    last_time_s: f64,
    rng: FastRng,
}

impl WeatherSimulation {
    pub fn new() -> Self {
        Self {
            particles: Vec::with_capacity(PARTICLE_POOL_SIZE),
            effect: WeatherEffectKind::None,
            is_light: false,
            enabled: true,
            last_time_s: 0.0,
            rng: FastRng::new(2026),
        }
    }

    pub fn configure(
        &mut self,
        effect: WeatherEffectKind,
        is_light: bool,
        enabled: bool,
        width: f32,
        height: f32,
    ) {
        if self.effect == effect && self.is_light == is_light && self.enabled == enabled {
            return;
        }
        self.effect = effect;
        self.is_light = is_light;
        self.enabled = enabled;
        self.rebuild(width, height);
    }

    pub fn particles(&self) -> &[Particle] {
        if !self.enabled || self.effect == WeatherEffectKind::None {
            &[]
        } else {
            &self.particles
        }
    }

    pub fn update(&mut self, elapsed_seconds: f64, width: f32, height: f32) {
        if !self.enabled || self.effect == WeatherEffectKind::None || self.particles.is_empty() {
            return;
        }

        let dt = if self.last_time_s <= 0.0 {
            0.033
        } else {
            (elapsed_seconds - self.last_time_s).clamp(0.005, 0.08)
        } as f32;
        self.last_time_s = elapsed_seconds;

        let w = width.max(900.0);
        let h = height.max(650.0);
        let t = elapsed_seconds as f32;

        for p in &mut self.particles {
            let sway = (t * p.sway_freq + p.phase).sin() * p.sway_amp;
            p.x += (p.vx + sway) * dt;
            p.y += p.vy * dt;
            p.angle += p.spin * dt;

            if p.vy > 0.0 && p.y > h + 30.0 {
                p.y = -24.0;
                p.x = self.rng.next_f32() * w;
            } else if p.vy < 0.0 && p.y < -30.0 {
                p.y = h + 24.0;
                p.x = self.rng.next_f32() * w;
            } else if p.vy.abs() < 1.0 {
                if p.x > w + 20.0 {
                    p.x = -16.0;
                }
                if p.x < -20.0 {
                    p.x = w + 16.0;
                }
            }

            if p.x > w + 40.0 {
                p.x = -30.0;
            }
            if p.x < -40.0 {
                p.x = w + 30.0;
            }

            if p.pulse_speed > 0.0 {
                let pulse = 0.55 + 0.45 * (t * p.pulse_speed + p.phase).sin();
                p.current_opacity = p.base_opacity * pulse;
            } else {
                p.current_opacity = p.base_opacity;
            }
        }
    }

    fn rebuild(&mut self, width: f32, height: f32) {
        self.particles.clear();
        self.last_time_s = 0.0;
        self.rng = FastRng::new(2026);

        if !self.enabled || self.effect == WeatherEffectKind::None {
            return;
        }

        let w = width.max(1100.0);
        let h = height.max(750.0);
        for i in 0..PARTICLE_POOL_SIZE {
            let p = self.create_particle(i, w, h);
            self.particles.push(p);
        }
    }

    fn create_particle(&mut self, index: usize, width: f32, height: f32) -> Particle {
        let x = self.rng.next_f32() * width;
        let y = self.rng.next_f32() * height;
        let phase = self.rng.next_f32() * std::f32::consts::TAU;
        let light = self.is_light;

        match self.effect {
            WeatherEffectKind::Snow => self.make_snow(x, y, phase, light),
            WeatherEffectKind::RainAndPetals => {
                if index % 4 == 0 {
                    self.make_petal(x, y, phase, light)
                } else {
                    self.make_rain(x, y, phase, light)
                }
            }
            WeatherEffectKind::SunMotes => {
                let pal = if light {
                    [
                        ArgbColor::argb(165, 245, 158, 11),
                        ArgbColor::argb(150, 217, 119, 6),
                        ArgbColor::argb(155, 250, 204, 21),
                    ]
                } else {
                    [
                        ArgbColor::argb(190, 253, 224, 71),
                        ArgbColor::argb(170, 251, 191, 36),
                        ArgbColor::argb(150, 254, 240, 138),
                    ]
                };
                self.make_mote(x, y, phase, &pal, -28.0, -10.0, 4.0, 10.0)
            }
            WeatherEffectKind::AutumnLeaves => self.make_leaf(x, y, phase, light),
            WeatherEffectKind::AuroraStars => {
                let pal = if light {
                    [
                        ArgbColor::argb(145, 15, 118, 110),
                        ArgbColor::argb(135, 147, 51, 234),
                        ArgbColor::argb(135, 5, 150, 105),
                    ]
                } else {
                    [
                        ArgbColor::argb(190, 94, 234, 212),
                        ArgbColor::argb(175, 192, 132, 252),
                        ArgbColor::argb(180, 52, 211, 153),
                    ]
                };
                self.make_star(x, y, phase, &pal)
            }
            WeatherEffectKind::NeonSparks => self.make_spark(x, y, phase, light),
            WeatherEffectKind::CosmicStars => {
                let pal = if light {
                    [
                        ArgbColor::argb(145, 79, 70, 229),
                        ArgbColor::argb(135, 124, 58, 237),
                        ArgbColor::argb(130, 59, 130, 246),
                    ]
                } else {
                    [
                        ArgbColor::argb(205, 224, 231, 255),
                        ArgbColor::argb(180, 196, 181, 253),
                        ArgbColor::argb(175, 165, 180, 252),
                    ]
                };
                self.make_star(x, y, phase, &pal)
            }
            WeatherEffectKind::OceanBubbles => self.make_bubble(x, y, phase, light),
            WeatherEffectKind::Embers => {
                let pal = if light {
                    [
                        ArgbColor::argb(165, 225, 29, 72),
                        ArgbColor::argb(155, 234, 88, 12),
                        ArgbColor::argb(150, 245, 158, 11),
                    ]
                } else {
                    [
                        ArgbColor::argb(200, 251, 113, 133),
                        ArgbColor::argb(195, 251, 146, 60),
                        ArgbColor::argb(190, 251, 191, 36),
                    ]
                };
                self.make_mote(x, y, phase, &pal, -58.0, -24.0, 3.0, 7.5)
            }
            WeatherEffectKind::Fireplace => {
                if index % 3 == 0 {
                    self.make_flame(x, height, phase, light)
                } else {
                    let pal = if light {
                        [
                            ArgbColor::argb(175, 234, 88, 12),
                            ArgbColor::argb(170, 220, 38, 38),
                            ArgbColor::argb(165, 245, 158, 11),
                        ]
                    } else {
                        [
                            ArgbColor::argb(220, 251, 146, 60),
                            ArgbColor::argb(215, 251, 191, 36),
                            ArgbColor::argb(200, 248, 113, 113),
                        ]
                    };
                    self.make_mote(x, y, phase, &pal, -72.0, -34.0, 3.5, 8.0)
                }
            }
            WeatherEffectKind::Aquarium => {
                if index % 3 == 0 {
                    self.make_fish(x, y, phase, index % 2 == 0, light)
                } else {
                    self.make_bubble(x, y, phase, light)
                }
            }
            WeatherEffectKind::Bonsai => self.make_bonsai_leaf(x, y, phase, index % 2 == 0, light),
            WeatherEffectKind::None => self.make_snow(x, y, phase, light),
        }
    }

    fn make_snow(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let size = 3.2 + self.rng.next_f32() * 5.8;
        let fill = if light {
            ArgbColor::argb(175, 56, 189, 248)
        } else {
            ArgbColor::argb(215, 232, 244, 255)
        };
        let stroke = if light {
            Some(ArgbColor::argb(195, 255, 255, 255))
        } else {
            None
        };
        let base_opacity = 0.35 + self.rng.next_f32() * 0.55;
        Particle {
            shape: ParticleShape::Circle,
            x,
            y,
            width: size,
            height: size,
            vx: -6.0 + self.rng.next_f32() * 12.0,
            vy: 28.0 + self.rng.next_f32() * 44.0,
            sway_freq: 0.9 + self.rng.next_f32() * 1.1,
            sway_amp: 14.0 + self.rng.next_f32() * 18.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.8,
            phase,
            fill,
            stroke,
            stroke_width: if light { 1.0 } else { 0.0 },
        }
    }

    fn make_rain(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let len = 14.0 + self.rng.next_f32() * 16.0;
        let fill = if light {
            ArgbColor::argb(120, 2, 132, 199)
        } else {
            ArgbColor::argb(145, 125, 211, 252)
        };
        let base_opacity = 0.28 + self.rng.next_f32() * 0.42;
        Particle {
            shape: ParticleShape::RoundedRect,
            x,
            y,
            width: 1.8,
            height: len,
            vx: -42.0,
            vy: 260.0 + self.rng.next_f32() * 160.0,
            sway_freq: 0.0,
            sway_amp: 0.0,
            spin: 0.0,
            angle: 12.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_petal(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let w = 7.0 + self.rng.next_f32() * 6.0;
        let fill = if light {
            ArgbColor::argb(180, 236, 72, 153)
        } else {
            ArgbColor::argb(190, 249, 168, 212)
        };
        let base_opacity = 0.45 + self.rng.next_f32() * 0.40;
        Particle {
            shape: ParticleShape::Oval,
            x,
            y,
            width: w,
            height: w * 0.52,
            vx: 12.0 + self.rng.next_f32() * 18.0,
            vy: 36.0 + self.rng.next_f32() * 28.0,
            sway_freq: 1.4 + self.rng.next_f32(),
            sway_amp: 26.0,
            spin: -45.0 + self.rng.next_f32() * 90.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_leaf(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let pal = if light {
            [
                ArgbColor::argb(190, 234, 88, 12),
                ArgbColor::argb(185, 220, 38, 38),
                ArgbColor::argb(185, 217, 119, 6),
            ]
        } else {
            [
                ArgbColor::argb(200, 251, 146, 60),
                ArgbColor::argb(195, 248, 113, 113),
                ArgbColor::argb(195, 251, 191, 36),
            ]
        };
        let size = 9.0 + self.rng.next_f32() * 7.0;
        let fill = *self.rng.choose(&pal);
        let base_opacity = 0.50 + self.rng.next_f32() * 0.40;
        Particle {
            shape: ParticleShape::Leaf,
            x,
            y,
            width: size,
            height: size,
            vx: 10.0 + self.rng.next_f32() * 24.0,
            vy: 34.0 + self.rng.next_f32() * 34.0,
            sway_freq: 1.1 + self.rng.next_f32() * 0.9,
            sway_amp: 28.0 + self.rng.next_f32() * 20.0,
            spin: -65.0 + self.rng.next_f32() * 130.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_mote(
        &mut self,
        x: f32,
        y: f32,
        phase: f32,
        palette: &[ArgbColor],
        vy_min: f32,
        vy_max: f32,
        min_size: f32,
        max_size: f32,
    ) -> Particle {
        let size = min_size + self.rng.next_f32() * (max_size - min_size);
        let fill = *self.rng.choose(palette);
        let vy = vy_min + self.rng.next_f32() * (vy_max - vy_min);
        let base_opacity = 0.45 + self.rng.next_f32() * 0.45;
        Particle {
            shape: ParticleShape::Circle,
            x,
            y,
            width: size,
            height: size,
            vx: -10.0 + self.rng.next_f32() * 20.0,
            vy,
            sway_freq: 0.8 + self.rng.next_f32() * 1.3,
            sway_amp: 16.0 + self.rng.next_f32() * 18.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 1.4 + self.rng.next_f32() * 1.8,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_star(&mut self, x: f32, y: f32, phase: f32, palette: &[ArgbColor]) -> Particle {
        let size = 2.5 + self.rng.next_f32() * 4.5;
        let fill = *self.rng.choose(palette);
        let base_opacity = 0.35 + self.rng.next_f32() * 0.60;
        Particle {
            shape: ParticleShape::Circle,
            x,
            y,
            width: size,
            height: size,
            vx: 3.0 + self.rng.next_f32() * 7.0,
            vy: 0.0,
            sway_freq: 0.4,
            sway_amp: 3.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 1.2 + self.rng.next_f32() * 2.4,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_spark(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let pal = if light {
            [
                ArgbColor::argb(165, 219, 39, 119),
                ArgbColor::argb(165, 8, 145, 178),
                ArgbColor::argb(160, 147, 51, 234),
            ]
        } else {
            [
                ArgbColor::argb(205, 244, 114, 182),
                ArgbColor::argb(205, 34, 211, 238),
                ArgbColor::argb(195, 192, 132, 252),
            ]
        };
        let len = 8.0 + self.rng.next_f32() * 12.0;
        let fill = *self.rng.choose(&pal);
        let base_opacity = 0.40 + self.rng.next_f32() * 0.50;
        Particle {
            shape: ParticleShape::RoundedRect,
            x,
            y,
            width: 2.4,
            height: len,
            vx: 22.0 + self.rng.next_f32() * 30.0,
            vy: -75.0 - self.rng.next_f32() * 75.0,
            sway_freq: 1.5,
            sway_amp: 14.0,
            spin: 0.0,
            angle: 16.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 2.2 + self.rng.next_f32() * 2.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_bubble(&mut self, x: f32, y: f32, phase: f32, light: bool) -> Particle {
        let size = 6.0 + self.rng.next_f32() * 13.0;
        let stroke = if light {
            ArgbColor::argb(150, 8, 145, 178)
        } else {
            ArgbColor::argb(175, 103, 232, 249)
        };
        let fill = if light {
            ArgbColor::argb(35, 6, 182, 212)
        } else {
            ArgbColor::argb(28, 103, 232, 249)
        };
        let base_opacity = 0.35 + self.rng.next_f32() * 0.45;
        Particle {
            shape: ParticleShape::Circle,
            x,
            y,
            width: size,
            height: size,
            vx: -5.0 + self.rng.next_f32() * 10.0,
            vy: -26.0 - self.rng.next_f32() * 34.0,
            sway_freq: 1.0 + self.rng.next_f32(),
            sway_amp: 14.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.6,
            phase,
            fill,
            stroke: Some(stroke),
            stroke_width: 1.2,
        }
    }

    fn make_flame(&mut self, x: f32, height: f32, phase: f32, light: bool) -> Particle {
        let pal = if light {
            [
                ArgbColor::argb(145, 234, 88, 12),
                ArgbColor::argb(140, 245, 158, 11),
                ArgbColor::argb(135, 220, 38, 38),
            ]
        } else {
            [
                ArgbColor::argb(175, 251, 146, 60),
                ArgbColor::argb(165, 251, 191, 36),
                ArgbColor::argb(160, 239, 68, 68),
            ]
        };
        let w = 14.0 + self.rng.next_f32() * 16.0;
        let h = w * 1.65;
        let fill = *self.rng.choose(&pal);
        let y = height - h * 0.6 - self.rng.next_f32() * (height * 0.32);
        let base_opacity = 0.32 + self.rng.next_f32() * 0.38;
        Particle {
            shape: ParticleShape::Flame,
            x,
            y,
            width: w,
            height: h,
            vx: -6.0 + self.rng.next_f32() * 12.0,
            vy: -42.0 - self.rng.next_f32() * 36.0,
            sway_freq: 2.2 + self.rng.next_f32() * 1.4,
            sway_amp: 12.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 2.8 + self.rng.next_f32() * 2.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_fish(&mut self, x: f32, y: f32, phase: f32, swim_right: bool, light: bool) -> Particle {
        let pal = if light {
            [
                ArgbColor::argb(155, 2, 132, 199),
                ArgbColor::argb(150, 249, 115, 22),
                ArgbColor::argb(145, 13, 148, 136),
                ArgbColor::argb(145, 225, 29, 72),
            ]
        } else {
            [
                ArgbColor::argb(165, 56, 189, 248),
                ArgbColor::argb(165, 251, 146, 60),
                ArgbColor::argb(160, 45, 212, 191),
                ArgbColor::argb(160, 251, 113, 133),
            ]
        };
        let len = 22.0 + self.rng.next_f32() * 16.0;
        let h = len * 0.48;
        let fill = *self.rng.choose(&pal);
        let speed = 28.0 + self.rng.next_f32() * 34.0;
        let base_opacity = 0.35 + self.rng.next_f32() * 0.40;
        Particle {
            shape: if swim_right {
                ParticleShape::FishRight
            } else {
                ParticleShape::FishLeft
            },
            x,
            y,
            width: len,
            height: h,
            vx: if swim_right { speed } else { -speed },
            vy: -3.0 + self.rng.next_f32() * 6.0,
            sway_freq: 1.3 + self.rng.next_f32() * 0.8,
            sway_amp: 6.0,
            spin: 0.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }

    fn make_bonsai_leaf(
        &mut self,
        x: f32,
        y: f32,
        phase: f32,
        is_blossom: bool,
        light: bool,
    ) -> Particle {
        let pal = match (is_blossom, light) {
            (true, true) => [
                ArgbColor::argb(175, 236, 72, 153),
                ArgbColor::argb(165, 244, 114, 182),
            ],
            (true, false) => [
                ArgbColor::argb(185, 249, 168, 212),
                ArgbColor::argb(175, 244, 114, 182),
            ],
            (false, true) => [
                ArgbColor::argb(165, 21, 128, 61),
                ArgbColor::argb(160, 101, 163, 13),
            ],
            (false, false) => [
                ArgbColor::argb(185, 74, 222, 128),
                ArgbColor::argb(175, 163, 230, 53),
            ],
        };
        let size = 7.0 + self.rng.next_f32() * 5.5;
        let fill = *self.rng.choose(&pal);
        let base_opacity = 0.42 + self.rng.next_f32() * 0.38;
        Particle {
            shape: ParticleShape::Leaf,
            x,
            y,
            width: size,
            height: size,
            vx: 8.0 + self.rng.next_f32() * 14.0,
            vy: 22.0 + self.rng.next_f32() * 20.0,
            sway_freq: 0.9 + self.rng.next_f32() * 0.8,
            sway_amp: 22.0,
            spin: -40.0 + self.rng.next_f32() * 80.0,
            angle: 0.0,
            base_opacity,
            current_opacity: base_opacity,
            pulse_speed: 0.0,
            phase,
            fill,
            stroke: None,
            stroke_width: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AmbientOrbState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
    pub color: ArgbColor,
}

/// Computes the 4 ambient orb positions & drifting HSL colors matching FlashTest MainWindow.xaml.cs.
pub fn compute_ambient_orbs(
    palette: &ThemeSurfacePalette,
    t: f64,
    actual_width: f64,
    actual_height: f64,
) -> [AmbientOrbState; 4] {
    let w = actual_width.max(900.0);
    let h = actual_height.max(650.0);
    let drift = palette.orb_hue_drift;
    let sat = palette.orb_saturation;
    let lit = palette.orb_lightness;

    let c1 = hsl_to_color(palette.orb_hue1 + (t * 0.30).sin() * drift, sat, lit);
    let c2 = hsl_to_color(palette.orb_hue2 + (t * 0.26).cos() * drift, sat, lit);
    let c3 = hsl_to_color(palette.orb_hue3 + (t * 0.22 + 1.2).sin() * drift, sat, lit);
    let c4 = hsl_to_color(palette.orb_hue4 + (t * 0.28 + 2.1).cos() * drift, sat, lit);

    [
        AmbientOrbState {
            x: (-160.0 + (t * 0.23).sin() * (w * 0.24) + w * 0.14) as f32,
            y: (-200.0 + (t * 0.19).cos() * (h * 0.20) + h * 0.12) as f32,
            width: 640.0,
            height: 640.0,
            opacity: 0.32,
            color: c1,
        },
        AmbientOrbState {
            x: (w * 0.55 + (t * 0.21).cos() * (w * 0.22)) as f32,
            y: (-140.0 + (t * 0.17).sin() * (h * 0.24) + h * 0.16) as f32,
            width: 680.0,
            height: 680.0,
            opacity: 0.28,
            color: c2,
        },
        AmbientOrbState {
            x: (w * 0.22 + (t * 0.16 + 1.4).sin() * (w * 0.26)) as f32,
            y: (h * 0.48 + (t * 0.22 + 0.8).cos() * (h * 0.20)) as f32,
            width: 640.0,
            height: 560.0,
            opacity: 0.24,
            color: c3,
        },
        AmbientOrbState {
            x: (w * 0.62 + (t * 0.18 + 2.2).cos() * (w * 0.20)) as f32,
            y: (h * 0.45 + (t * 0.25 + 1.1).sin() * (h * 0.22)) as f32,
            width: 520.0,
            height: 520.0,
            opacity: 0.22,
            color: c4,
        },
    ]
}

