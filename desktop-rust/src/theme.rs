use eframe::egui::{self, Color32, Stroke};
use mcu_dynamiccolor::{
    DynamicColor, DynamicScheme, DynamicSchemeOptions, MaterialDynamicColors as Roles, Variant,
};
use mcu_hct::Hct;
use mcu_palettes::TonalPalette;

pub const DEFAULT_SEED: u32 = 0xED5564;
pub const SWATCHES: &[(&str, u32)] = &[
    ("Red", DEFAULT_SEED),
    ("Blue", 0x2196F3),
    ("Green", 0x4CAF50),
    ("Orange", 0xFF9800),
    ("Purple", 0x9C27B0),
    ("Teal", 0x00BCD4),
    ("Pink", 0xE91E63),
    ("Gray", 0x607D8B),
    ("Rose", 0xF06292),
    ("Berry", 0xAD1457),
    ("Coral", 0xFF7043),
    ("Apricot", 0xFFAB91),
    ("Amber", 0xFFC107),
    ("Sand", 0xC8A873),
    ("Lime", 0x9ACA32),
    ("Olive", 0x827717),
    ("Forest", 0x2E7D32),
    ("Mint", 0x54C8A5),
    ("Jade", 0x008A70),
    ("Sky", 0x5CBFFF),
    ("Ocean", 0x0077B6),
    ("Indigo", 0x5654D4),
    ("Lavender", 0xB39DDB),
    ("Orchid", 0xC77DDC),
    ("Stone", 0x827972),
    ("Silver", 0xC2CBD4),
];

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Scheme {
    #[default]
    Auto,
    TonalSpot,
    Content,
    Expressive,
    Fidelity,
    FruitSalad,
    Monochrome,
    Neutral,
    Rainbow,
    Vibrant,
}

impl Scheme {
    pub const ALL: [Self; 10] = [
        Self::Auto,
        Self::TonalSpot,
        Self::Content,
        Self::Expressive,
        Self::Fidelity,
        Self::FruitSalad,
        Self::Monochrome,
        Self::Neutral,
        Self::Rainbow,
        Self::Vibrant,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::TonalSpot => "Tonal Spot",
            Self::Content => "Content",
            Self::Expressive => "Expressive",
            Self::Fidelity => "Fidelity",
            Self::FruitSalad => "Fruit Salad",
            Self::Monochrome => "Monochrome",
            Self::Neutral => "Neutral",
            Self::Rainbow => "Rainbow",
            Self::Vibrant => "Vibrant",
        }
    }

    pub fn variant(self, colorfulness: Option<f32>) -> Variant {
        match self {
            Self::Auto if colorfulness.is_some_and(|value| value < 40.0) => Variant::Neutral,
            Self::Auto | Self::TonalSpot => Variant::TonalSpot,
            Self::Content => Variant::Content,
            Self::Expressive => Variant::Expressive,
            Self::Fidelity => Variant::Fidelity,
            Self::FruitSalad => Variant::FruitSalad,
            Self::Monochrome => Variant::Monochrome,
            Self::Neutral => Variant::Neutral,
            Self::Rainbow => Variant::Rainbow,
            Self::Vibrant => Variant::Vibrant,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color32,
    pub low: Color32,
    pub container: Color32,
    pub high: Color32,
    pub highest: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub primary: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub secondary_container: Color32,
    pub tertiary_container: Color32,
    pub selected: Color32,
    pub on_primary: Color32,
    pub on_selected: Color32,
}

impl Palette {
    pub fn new(seed: u32, pure_black: bool) -> Self {
        Self::with_variant(seed, pure_black, Variant::TonalSpot)
    }

    fn with_variant(seed: u32, pure_black: bool, variant: Variant) -> Self {
        Self::material(seed, pure_black, variant, true)
    }

    fn material(seed: u32, pure_black: bool, variant: Variant, dark: bool) -> Self {
        // The Kotlin call uses primary=seed, which overrides the primary palette
        // while keeping Tonal Spot for the remaining palettes.
        let source = Hct::from_int(seed | 0xFF000000);
        let mut options = DynamicSchemeOptions::new(source, variant, 0.0, dark);
        if variant == Variant::TonalSpot {
            options.primary_palette = Some(TonalPalette::from_hct(source));
        }
        let scheme = DynamicScheme::new(options);
        let role = |value: DynamicColor| rgb(value.get_argb(&scheme));
        let surface = |black, material| {
            if pure_black && dark {
                rgb(black)
            } else {
                role(material)
            }
        };
        Self {
            background: surface(0x000000, Roles::background()),
            low: surface(0x0A0A0A, Roles::surface_container_low()),
            container: surface(0x121212, Roles::surface_container()),
            high: surface(0x1E1E1E, Roles::surface_container_high()),
            highest: surface(0x282828, Roles::surface_container_highest()),
            outline: role(Roles::outline()),
            outline_variant: role(Roles::outline_variant()),
            text: role(Roles::on_surface()),
            muted: role(Roles::on_surface_variant()),
            primary: role(Roles::primary()),
            secondary: role(Roles::secondary()),
            tertiary: role(Roles::tertiary()),
            secondary_container: role(Roles::secondary_container()),
            tertiary_container: role(Roles::tertiary_container()),
            selected: role(Roles::primary_container()),
            on_primary: role(Roles::on_primary()),
            on_selected: role(Roles::on_primary_container()),
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        let dark = self.text.r() > self.background.r();
        if style.visuals.dark_mode != dark {
            style.visuals = if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
        }
        style.visuals.panel_fill = self.background;
        style.visuals.window_fill = self.container;
        style.visuals.extreme_bg_color = self.low;
        style.visuals.override_text_color = Some(self.text);
        style.visuals.selection.bg_fill = self.selected;
        style.visuals.selection.stroke = Stroke::new(1.0_f32, self.primary);
        style.visuals.widgets.noninteractive.bg_fill = self.low;
        style.visuals.widgets.inactive.bg_fill = self.high;
        style.visuals.widgets.inactive.weak_bg_fill = self.high;
        style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        style.visuals.widgets.hovered.bg_fill = self.highest;
        style.visuals.widgets.hovered.weak_bg_fill = self.highest;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.outline_variant);
        style.visuals.widgets.active.bg_fill = self.selected;
        style.visuals.widgets.active.weak_bg_fill = self.selected;
        style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.primary);
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            widget.corner_radius = egui::CornerRadius::same(7);
        }
        ctx.set_style(style);
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("studio-palette"), self));
    }
}

pub fn palette(ctx: &egui::Context) -> Palette {
    ctx.data(|data| data.get_temp(egui::Id::new("studio-palette")))
        .unwrap_or_else(|| Palette::new(DEFAULT_SEED, true))
}

pub fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

fn blend_seed(from: u32, to: u32, fraction: f32) -> u32 {
    use palette::{FromColor, Mix, Oklab, Srgb};

    let to_oklab = |seed| {
        let [r, g, b, _] = rgb(seed).to_array();
        Oklab::from_color(Srgb::new(r, g, b).into_linear::<f32>())
    };
    // Compose interpolates its animation vector in Oklab.
    let blended = to_oklab(from).mix(to_oklab(to), fraction);
    let Srgb {
        red, green, blue, ..
    } = Srgb::from_color(blended).into_format::<u8>();
    (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue)
}

pub struct AnimatedPalette {
    external: Option<Palette>,
    dark: bool,
    shown: u32,
    origin: u32,
    target: u32,
    pure_black: bool,
    started: std::time::Instant,
    floating: Palette,
    variant: Variant,
}

impl AnimatedPalette {
    pub fn new(ctx: &egui::Context, seed: u32, pure_black: bool, variant: Variant) -> Self {
        Palette::with_variant(seed, pure_black, variant).apply(ctx);
        Self {
            external: None,
            dark: true,
            shown: seed,
            origin: seed,
            target: seed,
            pure_black,
            started: std::time::Instant::now(),
            floating: Palette::with_variant(seed, false, variant),
            variant,
        }
    }

    pub fn target_seed(&self) -> u32 {
        self.target
    }

    pub fn variant(&self) -> Variant {
        self.variant
    }

    pub fn accent(&self) -> Color32 {
        self.floating.primary
    }

    pub fn floating(&self) -> Palette {
        self.floating
    }

    pub fn external_palette(
        &mut self,
        ctx: &egui::Context,
        external: Option<Palette>,
        dark: bool,
        black: bool,
    ) -> bool {
        if let Some(mut palette) = external {
            if self.external != external || self.dark != dark || self.pure_black != black {
                self.floating = palette;
                if dark && black {
                    palette.background = rgb(0);
                    palette.low = rgb(0x0a0a0a);
                    palette.container = rgb(0x121212);
                    palette.high = rgb(0x1e1e1e);
                    palette.highest = rgb(0x282828);
                }
                palette.apply(ctx);
                self.external = external;
                self.dark = dark;
                self.pure_black = black;
            }
            return true;
        }
        if self.external.take().is_some() {
            self.dark = !dark;
        }
        false
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        seed: u32,
        pure_black: bool,
        variant: Variant,
        dark: bool,
        animate: bool,
    ) {
        if seed != self.target {
            self.origin = self.shown;
            self.target = seed;
            self.started = std::time::Instant::now();
        }
        let elapsed = self.started.elapsed().as_secs_f32() / 0.6;
        let next = if !animate || elapsed >= 1.0 || self.origin == self.target {
            self.target
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            blend_seed(self.origin, self.target, fast_out_slow_in(elapsed))
        };
        if self.dark != dark
            || next != self.shown
            || self.pure_black != pure_black
            || self.variant != variant
        {
            if self.dark != dark || next != self.shown || self.variant != variant {
                self.floating = Palette::material(next, false, variant, dark);
            }
            self.shown = next;
            self.pure_black = pure_black;
            self.variant = variant;
            self.dark = dark;
            Palette::material(next, pure_black, variant, dark).apply(ctx);
        }
    }
}

pub fn fast_out_slow_in(fraction: f32) -> f32 {
    if fraction <= 0. || fraction >= 1. {
        return fraction.clamp(0., 1.);
    }
    let bezier = |t: f32, a: f32, b: f32| {
        let r = 1.0 - t;
        3.0 * r * r * t * a + 3.0 * r * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = (low + high) * 0.5;
        if bezier(middle, 0.4, 0.2) < fraction {
            low = middle;
        } else {
            high = middle;
        }
    }
    bezier((low + high) * 0.5, 0.0, 1.0)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_tracks_artwork_colorfulness_and_schemes_change_accent_roles() {
        assert_eq!(Scheme::Auto.variant(Some(20.0)), Variant::Neutral);
        assert_eq!(Scheme::Auto.variant(Some(70.0)), Variant::TonalSpot);
        assert_eq!(Scheme::Auto.variant(None), Variant::TonalSpot);
        let expressive = Palette::with_variant(DEFAULT_SEED, false, Variant::Expressive);
        let monochrome = Palette::with_variant(DEFAULT_SEED, false, Variant::Monochrome);
        assert_ne!(expressive.primary, monochrome.primary);
        assert_ne!(expressive.secondary, expressive.tertiary);
        assert_eq!(monochrome.primary.r(), monochrome.primary.b());
    }

    #[test]
    fn matches_materialkolor_tonal_spot_reference_roles() {
        // Produced by material-color-utilities-jvm 2.0.0 (the desktop Kotlin dependency).
        for (seed, expected) in [
            (0xED5564, [0x1A1111, 0x322828, 0xFFB3B5, 0x900927, 0x680018]),
            (0x2196F3, [0x111418, 0x272A2F, 0x9ECAFF, 0x00497D, 0x003258]),
            (0x4CAF50, [0x10140F, 0x272B25, 0x78DC77, 0x005313, 0x00390A]),
            (0xFF9800, [0x19120C, 0x302822, 0xFFB870, 0x693C00, 0x4A2800]),
            (0x9C27B0, [0x171216, 0x2E282D, 0xF9ABFF, 0x7B008F, 0x570066]),
            (0x00BCD4, [0x0E1416, 0x252B2C, 0x44D8F1, 0x004E59, 0x00363E]),
            (0xE91E63, [0x191112, 0x312829, 0xFFB2BE, 0x900038, 0x660025]),
            (0x607D8B, [0x0F1417, 0x262B2D, 0xADCBDA, 0x2E4B57, 0x163440]),
        ] {
            let theme = Palette::new(seed, false);
            assert_eq!(
                [
                    theme.background,
                    theme.high,
                    theme.primary,
                    theme.selected,
                    theme.on_primary
                ],
                expected.map(rgb)
            );
        }
    }

    #[test]
    fn pure_black_preserves_the_accent() {
        let black = Palette::new(0x2196F3, true);
        assert_eq!(black.background, Color32::BLACK);
        assert_eq!(black.low, rgb(0x0A0A0A));
        assert_eq!(black.high, rgb(0x1E1E1E));
        assert_eq!(black.primary, Palette::new(0x2196F3, false).primary);
    }
}

#[test]
fn motion_reaches_exact_endpoints() {
    assert_eq!(fast_out_slow_in(0.), 0.);
    assert_eq!(fast_out_slow_in(1.), 1.);
    let samples = (0..=100).map(|i| fast_out_slow_in(i as f32 / 100.));
    assert!(samples.is_sorted());
}
