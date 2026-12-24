use crate::gemini::ASPECTS;

#[derive(Debug, PartialEq)]
pub struct ImageOpts {
    pub prompt: String,
    pub aspect: Option<String>,
    pub output_dir: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug)]
pub enum Parsed<T> {
    Help,
    Run(T),
}

/// `--json` adalah flag global: boleh di posisi mana saja, lalu dibuang dari daftar argumen.
pub fn strip_json_flag(args: Vec<String>) -> (Vec<String>, bool) {
    let mut json = false;
    let rest = args
        .into_iter()
        .filter(|a| {
            if a == "--json" {
                json = true;
                false
            } else {
                true
            }
        })
        .collect();
    (rest, json)
}

pub fn parse_image(args: &[String]) -> Result<Parsed<ImageOpts>, String> {
    let mut prompt_parts: Vec<String> = Vec::new();
    let mut aspect: Option<String> = None;
    let mut output_dir: Option<String> = None;
    let mut filename: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-a" | "--aspect" => aspect = Some(take_value(args, &mut i, "--aspect")?),
            "-o" | "--out" => output_dir = Some(take_value(args, &mut i, "--out")?),
            "-f" | "--name" => filename = Some(take_value(args, &mut i, "--name")?),
            "-h" | "--help" => return Ok(Parsed::Help),
            other if other.starts_with('-') && other != "-" => {
                return Err(format!(
                    "Opsi tidak dikenal: {other}. Lihat `lovely-gemini help image`."
                ));
            }
            _ => prompt_parts.push(args[i].clone()),
        }
        i += 1;
    }
    let prompt = prompt_parts.join(" ").trim().to_string();
    if prompt.is_empty() {
        return Err(
            "prompt kosong. Contoh: lovely-gemini image \"kucing oranye di hutan salju\"".into(),
        );
    }
    let aspect = aspect.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
    if let Some(a) = &aspect {
        if !ASPECTS.contains(&a.as_str()) {
            return Err(format!(
                "aspect_ratio tidak didukung: {a} (pilih: {})",
                ASPECTS.join(", ")
            ));
        }
    }
    Ok(Parsed::Run(ImageOpts {
        prompt,
        aspect,
        output_dir,
        filename,
    }))
}

fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} butuh nilai"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn strips_json_anywhere() {
        let (rest, json) = strip_json_flag(s(&["image", "--json", "kucing", "--json"]));
        assert!(json);
        assert_eq!(rest, s(&["image", "kucing"]));
        let (rest, json) = strip_json_flag(s(&["models"]));
        assert!(!json);
        assert_eq!(rest, s(&["models"]));
    }

    #[test]
    fn image_joins_unquoted_prompt_and_flags_anywhere() {
        let p = parse_image(&s(&["kucing", "-a", "16:9", "oranye", "di", "-o", "C:\\out", "salju", "-f", "kucing"]));
        let Parsed::Run(o) = p.unwrap() else { panic!("help") };
        assert_eq!(o.prompt, "kucing oranye di salju");
        assert_eq!(o.aspect.as_deref(), Some("16:9"));
        assert_eq!(o.output_dir.as_deref(), Some("C:\\out"));
        assert_eq!(o.filename.as_deref(), Some("kucing"));
    }

    #[test]
    fn image_defaults_and_empty_aspect_means_default() {
        let Parsed::Run(o) = parse_image(&s(&["a", "banana", "-a", ""])).unwrap() else { panic!() };
        assert_eq!(o.prompt, "a banana");
        assert_eq!(o.aspect, None);
        assert_eq!(o.output_dir, None);
        assert_eq!(o.filename, None);
    }

    #[test]
    fn image_help() {
        assert!(matches!(parse_image(&s(&["-h"])), Ok(Parsed::Help)));
        assert!(matches!(parse_image(&s(&["kucing", "--help"])), Ok(Parsed::Help)));
    }

    #[test]
    fn image_usage_errors() {
        assert!(parse_image(&s(&[])).unwrap_err().contains("prompt kosong"));
        assert!(parse_image(&s(&["--bogus", "x"])).unwrap_err().contains("Opsi tidak dikenal"));
        assert!(parse_image(&s(&["x", "-a"])).unwrap_err().contains("--aspect butuh nilai"));
        let err = parse_image(&s(&["x", "-a", "21:9"])).unwrap_err();
        assert!(err.contains("tidak didukung") && err.contains("16:9"), "{err}");
        let Parsed::Run(o) = parse_image(&s(&["x", "-a", " 16:9 "])).unwrap() else { panic!() };
        assert_eq!(o.aspect.as_deref(), Some("16:9"));
    }

    #[test]
    fn dash_alone_is_prompt_text() {
        let Parsed::Run(o) = parse_image(&s(&["a", "-", "b"])).unwrap() else { panic!() };
        assert_eq!(o.prompt, "a - b");
    }
}
