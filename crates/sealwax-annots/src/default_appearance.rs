//! The default appearance of a variable text (`/DA`, ISO 32000-1 12.7.3.3): the operators a
//! viewer runs before drawing the text, as in `/Helv 9 Tf 0 g`.

/// What a `/DA` string says: the font size of `Tf`, the colour of the last `g`, `rg` or `k`.
#[derive(Debug, Default)]
pub(crate) struct DefaultAppearance {
    pub(crate) size: Option<f64>,
    pub(crate) color: Option<Vec<f64>>,
    /// The name `Tf` sets.
    pub(crate) font: Option<String>,
}

pub(crate) fn read(da: &str) -> DefaultAppearance {
    let mut found = DefaultAppearance::default();
    let mut operands: Vec<f64> = Vec::new();
    let mut last_name: Option<String> = None;
    for token in da.split_whitespace() {
        if let Some(value) = number(token) {
            operands.push(value);
            continue;
        }
        let wanted = match token {
            "g" => 1,
            "rg" => 3,
            "k" => 4,
            "Tf" => {
                found.size = operands.last().copied();
                found.font = last_name.take();
                0
            }
            _ => 0,
        };
        if wanted > 0 && operands.len() >= wanted {
            found.color = Some(operands[operands.len() - wanted..].to_vec());
        }
        // A name (the font) does not clear the operands of `Tf`.
        if let Some(name) = token.strip_prefix('/') {
            last_name = Some(name.to_owned()).filter(|n| !n.is_empty());
        } else {
            operands.clear();
        }
    }
    found
}

/// A finite number.
fn number(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_appearance_gives_its_size_and_color() {
        let found = read("0 0 1 rg /Helv 11 Tf");
        assert_eq!(found.size, Some(11.0));
        assert_eq!(found.color, Some(vec![0.0, 0.0, 1.0]));
        let found = read("/Helv 0 Tf 0.5 g");
        assert_eq!(found.size, Some(0.0));
        assert_eq!(found.color, Some(vec![0.5]));
    }
}
