//! The values the color of an SCSS variable is made of: colors, numbers and
//! calls of the color functions of Sass and Bootstrap.

use swlsp_lsp_protocol::Color;

use super::{
    hsl_to_rgb, named_color, parse_color_function, parse_float, parse_hex_color, rgb_to_hsl,
};

const WHITE: Color = gray(1.0);
const BLACK: Color = gray(0.0);

const fn gray(lightness: f64) -> Color {
    Color {
        red: lightness,
        green: lightness,
        blue: lightness,
        alpha: 1.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Value {
    Color(Color),
    Number { value: f64, is_percentage: bool },
}

impl Value {
    pub fn color(self) -> Option<Color> {
        match self {
            Self::Color(color) => Some(color),
            Self::Number { .. } => None,
        }
    }

    /// The share an amount or a weight stands for: `10%` and `10` are both a
    /// tenth.
    fn share(self) -> Option<f64> {
        match self {
            Self::Number { value, .. } if (-100.0..=100.0).contains(&value) => Some(value / 100.0),
            _ => None,
        }
    }

    /// An alpha value: `50%` or `.5`.
    fn alpha(self) -> Option<f64> {
        match self {
            Self::Number {
                value,
                is_percentage,
            } => {
                let alpha = if is_percentage { value / 100.0 } else { value };
                (0.0..=1.0).contains(&alpha).then_some(alpha)
            }
            Self::Color(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Expression {
    Value(Value),
    /// A variable, by its name without the `$`.
    Variable(String),
    Call {
        name: String,
        arguments: Vec<Expression>,
    },
}

impl Expression {
    /// Reads a whole value. `None` for anything but colors, numbers,
    /// variables and calls with those as positional arguments.
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text.trim();
        let expression = parse(&mut rest)?;
        rest.trim().is_empty().then_some(expression)
    }

    /// The names of its variables in source order.
    pub fn variables(&self) -> Vec<&str> {
        match self {
            Self::Value(_) => Vec::new(),
            Self::Variable(name) => vec![name],
            Self::Call { arguments, .. } => arguments.iter().flat_map(Self::variables).collect(),
        }
    }

    /// The names of the functions it calls.
    pub fn functions(&self) -> Vec<&str> {
        match self {
            Self::Value(_) | Self::Variable(_) => Vec::new(),
            Self::Call { name, arguments } => std::iter::once(name.as_str())
                .chain(arguments.iter().flat_map(Self::functions))
                .collect(),
        }
    }

    /// Its value, with those of its variables in source order.
    pub fn evaluate(&self, variables: &mut impl Iterator<Item = Value>) -> Option<Value> {
        match self {
            Self::Value(value) => Some(*value),
            Self::Variable(_) => variables.next(),
            Self::Call { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| argument.evaluate(variables))
                    .collect::<Option<Vec<Value>>>()?;
                call(name, &arguments).map(Value::Color)
            }
        }
    }
}

fn parse(rest: &mut &str) -> Option<Expression> {
    *rest = rest.trim_start();
    let text = *rest;
    let is_name = |char: char| char.is_alphanumeric() || matches!(char, '-' | '_');
    if let Some(variable) = text.strip_prefix('$') {
        let name = take(variable, is_name)?;
        *rest = &variable[name.len()..];
        return Some(Expression::Variable(name.to_owned()));
    }
    if let Some(hex) = text.strip_prefix('#') {
        let digits = take(hex, is_name)?;
        *rest = &hex[digits.len()..];
        return Some(Expression::Value(Value::Color(parse_hex_color(digits)?)));
    }
    if text.starts_with(|char: char| char.is_ascii_digit() || matches!(char, '.' | '-' | '+')) {
        let digits = take(text, |char| {
            char.is_ascii_digit() || matches!(char, '.' | '-' | '+')
        })?;
        let value = parse_float(digits)?;
        let after = &text[digits.len()..];
        let is_percentage = after.starts_with('%');
        *rest = &after[usize::from(is_percentage)..];
        // A length or an angle is no part of a color.
        return (!rest.starts_with(is_name)).then_some(Expression::Value(Value::Number {
            value,
            is_percentage,
        }));
    }
    let name = take(text, |char| is_name(char) || char == '.')?;
    let after = &text[name.len()..];
    if !after.starts_with('(') {
        *rest = after;
        let color = named_color(&name.to_lowercase())?;
        return Some(Expression::Value(Value::Color(parse_hex_color(&format!(
            "{color:06x}"
        ))?)));
    }
    if let Some(end) = after.find(')')
        && let Some(color) = parse_color_function(&text[..=name.len() + end])
    {
        *rest = &after[end + 1..];
        return Some(Expression::Value(Value::Color(color)));
    }
    *rest = &after[1..];
    let mut arguments = Vec::new();
    loop {
        arguments.push(parse(rest)?);
        *rest = rest.trim_start();
        if let Some(next) = rest.strip_prefix(',') {
            *rest = next;
        } else {
            *rest = rest.strip_prefix(')')?;
            return Some(Expression::Call {
                name: name
                    .strip_prefix("color.")
                    .unwrap_or(name)
                    .replace('_', "-"),
                arguments,
            });
        }
    }
}

/// The characters `text` starts with, at least one.
fn take(text: &str, matches: impl Fn(char) -> bool) -> Option<&str> {
    let end = text.find(|char| !matches(char)).unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

fn call(name: &str, arguments: &[Value]) -> Option<Color> {
    let (first, rest) = arguments.split_first()?;
    let color = first.color()?;
    match (name, rest) {
        ("rgb" | "rgba", [alpha]) => Some(Color {
            alpha: alpha.alpha()?,
            ..color
        }),
        ("mix", [other]) => mix(color, other.color()?, 0.5),
        ("mix", [other, weight]) => mix(color, other.color()?, weight.share()?),
        // Bootstrap's.
        ("tint-color", [weight]) => mix(WHITE, color, weight.share()?),
        ("shade-color", [weight]) => mix(BLACK, color, weight.share()?),
        ("shift-color", [weight]) => {
            let weight = weight.share()?;
            mix(
                if weight > 0.0 { BLACK } else { WHITE },
                color,
                weight.abs(),
            )
        }
        ("lighten", [amount]) => {
            let amount = amount.share()?;
            Some(with_hsl(color, |(h, s, l)| (h, s, l + amount)))
        }
        ("darken", [amount]) => {
            let amount = amount.share()?;
            Some(with_hsl(color, |(h, s, l)| (h, s, l - amount)))
        }
        ("saturate", [amount]) => {
            let amount = amount.share()?;
            Some(with_hsl(color, |(h, s, l)| (h, s + amount, l)))
        }
        ("desaturate", [amount]) => {
            let amount = amount.share()?;
            Some(with_hsl(color, |(h, s, l)| (h, s - amount, l)))
        }
        ("grayscale", []) => Some(with_hsl(color, |(h, _, l)| (h, 0.0, l))),
        ("complement", []) => Some(with_hsl(color, |(h, s, l)| ((h + 180.0) % 360.0, s, l))),
        ("invert", []) => Some(Color {
            red: 1.0 - color.red,
            green: 1.0 - color.green,
            blue: 1.0 - color.blue,
            alpha: color.alpha,
        }),
        ("opacify" | "fade-in", [amount]) => Some(Color {
            alpha: (color.alpha + amount.alpha()?).min(1.0),
            ..color
        }),
        ("transparentize" | "fade-out", [amount]) => Some(Color {
            alpha: (color.alpha - amount.alpha()?).max(0.0),
            ..color
        }),
        _ => None,
    }
}

fn with_hsl(color: Color, change: impl FnOnce((f64, f64, f64)) -> (f64, f64, f64)) -> Color {
    let (hue, saturation, lightness) = change(rgb_to_hsl(color.red, color.green, color.blue));
    let (red, green, blue) = hsl_to_rgb(hue, saturation.clamp(0.0, 1.0), lightness.clamp(0.0, 1.0));
    Color {
        red,
        green,
        blue,
        alpha: color.alpha,
    }
}

/// Sass's `mix`: `weight` is the share of `first`, more when it is less
/// transparent than `second`.
fn mix(first: Color, second: Color, weight: f64) -> Option<Color> {
    if !(0.0..=1.0).contains(&weight) {
        return None;
    }
    let scale = weight * 2.0 - 1.0;
    let distance = first.alpha - second.alpha;
    let combined = if (scale * distance + 1.0).abs() < f64::EPSILON {
        scale
    } else {
        (scale + distance) / (1.0 + scale * distance)
    };
    let share = f64::midpoint(combined, 1.0);
    let channel = |first: f64, second: f64| first * share + second * (1.0 - share);
    Some(Color {
        red: channel(first.red, second.red),
        green: channel(first.green, second.green),
        blue: channel(first.blue, second.blue),
        alpha: first.alpha * weight + second.alpha * (1.0 - weight),
    })
}
