//! The keyboard layouts and models of xkeyboard-config's registry (`rules/<rules>.xml`), and the
//! `[keyboard] layout`/`variant` pair as a list.

use roxmltree::{Document, Node, ParsingOptions};
use std::path::PathBuf;

/// xkb has four groups to a keymap.
pub const MAX_LAYOUTS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The code `[keyboard] layout` names ("us").
    pub name: String,
    /// The indicator's text ("en"); may be empty.
    pub short: String,
    pub description: String,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub short: String,
    pub description: String,
}

/// `name` is the code in `[keyboard] model` ("pc105").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Described {
    pub short: String,
    pub description: String,
}

/// `rules` "" means evdev.
pub fn registry_path(rules: &str) -> PathBuf {
    let root = std::env::var_os("XKB_CONFIG_ROOT")
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/X11/xkb"));
    let rules = if rules.is_empty() { "evdev" } else { rules };
    root.join("rules").join(format!("{rules}.xml"))
}

pub fn load(rules: &str) -> Vec<Layout> {
    read(rules).map_or_else(Vec::new, |xml| parse(&xml))
}

pub fn load_with_models(rules: &str) -> (Vec<Layout>, Vec<Model>) {
    read(rules).map_or_else(Default::default, |xml| (parse(&xml), parse_models(&xml)))
}

fn read(rules: &str) -> Option<String> {
    let path = registry_path(rules);
    std::fs::read_to_string(&path)
        .inspect_err(|e| log::warn!("xkb registry {}: {e}", path.display()))
        .ok()
}

fn open(xml: &str) -> Option<Document<'_>> {
    let options = ParsingOptions { allow_dtd: true, ..Default::default() };
    (Document::parse_with_options(xml, options))
        .inspect_err(|e| log::warn!("xkb registry: {e}"))
        .ok()
}

fn children<'a>(n: Node<'a, 'a>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    n.children().filter(move |c| c.has_tag_name(tag))
}

/// The items of the registry's list `tag`.
fn list<'a>(doc: &'a Document<'a>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    (doc.descendants().find(|n| n.has_tag_name(tag)).into_iter()).flat_map(|n| n.children())
}

fn text(item: Node, tag: &'static str) -> Option<String> {
    let t = children(item, tag).next()?;
    Some(t.text().unwrap_or_default().trim().to_string())
}

/// In the registry's order. A model with no name is left out.
pub fn parse_models(xml: &str) -> Vec<Model> {
    let Some(doc) = open(xml) else {
        return Vec::new();
    };
    list(&doc, "modelList")
        .filter_map(|model| {
            let item = children(model, "configItem").next()?;
            Some(Model {
                name: text(item, "name").filter(|n| !n.is_empty())?,
                description: text(item, "description").unwrap_or_default(),
            })
        })
        .collect()
}

pub fn parse(xml: &str) -> Vec<Layout> {
    let Some(doc) = open(xml) else {
        return Vec::new();
    };
    list(&doc, "layoutList")
        .filter_map(|layout| {
            let own = children(layout, "configItem").next()?;
            let variants = children(layout, "variantList")
                .flat_map(|list| children(list, "variant"))
                .filter_map(|v| {
                    let item = children(v, "configItem").next()?;
                    Some(Variant {
                        name: text(item, "name")?,
                        short: text(item, "shortDescription").unwrap_or_default(),
                        description: text(item, "description").unwrap_or_default(),
                    })
                })
                .collect();
            Some(Layout {
                name: text(own, "name")?,
                short: text(own, "shortDescription").unwrap_or_default(),
                description: text(own, "description").unwrap_or_default(),
                variants,
            })
        })
        .collect()
}

/// The variant's own text wins; an unknown code shows as itself.
pub fn describe(reg: &[Layout], layout: &str, variant: &str) -> Described {
    let found = reg.iter().find(|l| l.name == layout);
    let var = found.and_then(|l| {
        (!variant.is_empty()).then(|| l.variants.iter().find(|v| v.name == variant)).flatten()
    });
    let short = var
        .map(|v| v.short.as_str())
        .filter(|s| !s.is_empty())
        .or(found.map(|l| l.short.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or(layout);
    let description = match (var, found) {
        (Some(v), _) if !v.description.is_empty() => v.description.clone(),
        (_, Some(l)) if !l.description.is_empty() && variant.is_empty() => l.description.clone(),
        _ if variant.is_empty() => layout.to_string(),
        _ => format!("{layout} ({variant})"),
    };
    Described { short: short.to_uppercase(), description }
}

/// Pairs by position. An empty layout has none.
pub fn split(layout: &str, variant: &str) -> Vec<(String, String)> {
    if layout.trim().is_empty() {
        return Vec::new();
    }
    let mut variants = variant.split(',').map(str::trim);
    layout
        .split(',')
        .map(|l| {
            let v = variants.next().unwrap_or("");
            (l.trim().to_string(), v.to_string())
        })
        .collect()
}

/// The inverse of [`split`]; with no variant anywhere the variant string is empty, not a row of commas.
pub fn join(pairs: &[(String, String)]) -> (String, String) {
    let layout = pairs.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(",");
    let variant = if pairs.iter().all(|(_, v)| v.is_empty()) {
        String::new()
    } else {
        pairs.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(",")
    };
    (layout, variant)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?>
<xkbConfigRegistry version="1.1">
  <modelList>
    <model><configItem><name>pc105</name><description>Generic 105-key PC</description></configItem></model>
  </modelList>
  <layoutList>
    <layout>
      <configItem>
        <name>us</name>
        <!-- Keyboard indicator for English layouts -->
        <shortDescription>en</shortDescription>
        <description>English (US)</description>
      </configItem>
      <variantList>
        <variant>
          <configItem>
            <name>intl</name>
            <description>English (US, intl., with dead keys)</description>
          </configItem>
        </variant>
        <variant>
          <configItem popularity="exotic">
            <name>chr</name>
            <shortDescription>chr</shortDescription>
            <description>Cherokee &lt;x&gt; &amp; y</description>
          </configItem>
        </variant>
      </variantList>
    </layout>
    <layout>
      <configItem>
        <name>hu</name>
        <shortDescription>hu</shortDescription>
        <description>Hungarian</description>
      </configItem>
    </layout>
  </layoutList>
  <optionList>
    <group><configItem><name>grp</name><description>Switching</description></configItem></group>
  </optionList>
</xkbConfigRegistry>
"#;

    #[test]
    fn the_model_list_parses_apart_from_the_layouts() {
        assert_eq!(
            parse_models(XML),
            [Model { name: "pc105".into(), description: "Generic 105-key PC".into() }]
        );
        assert_eq!(parse(XML).len(), 2, "no model among the layouts");
        assert_eq!(parse_models("<xkbConfigRegistry/>"), []);
    }

    #[test]
    fn a_model_with_no_name_is_left_out_and_one_with_no_description_kept() {
        let xml = "<modelList>\
            <model><configItem><description>Nameless</description></configItem></model>\
            <model><configItem><name> </name><description>Blank</description></configItem></model>\
            <model><configItem><name>bare</name></configItem></model>\
            <model><configItem><name>empty</name><description></description></configItem></model>\
            </modelList>";
        assert_eq!(
            parse_models(xml),
            [
                Model { name: "bare".into(), description: String::new() },
                Model { name: "empty".into(), description: String::new() },
            ]
        );
    }

    #[test]
    fn the_layout_list_parses_with_its_variants() {
        let reg = parse(XML);
        assert_eq!(reg.len(), 2);
        assert_eq!(reg[0].name, "us");
        assert_eq!(reg[0].short, "en");
        assert_eq!(reg[0].description, "English (US)");
        assert_eq!(reg[0].variants.len(), 2);
        assert_eq!(reg[0].variants[0].name, "intl");
        assert_eq!(reg[0].variants[0].short, "", "a variant's short name is its own");
        assert_eq!(reg[0].variants[1].description, "Cherokee <x> & y");
        assert_eq!(reg[1].name, "hu");
        assert!(reg[1].variants.is_empty());
    }

    #[test]
    fn describe_takes_the_variant_first_and_falls_back_to_the_code() {
        let reg = parse(XML);
        let d = describe(&reg, "us", "");
        assert_eq!((d.short.as_str(), d.description.as_str()), ("EN", "English (US)"));
        let d = describe(&reg, "us", "intl");
        assert_eq!(d.short, "EN", "no short name of its own: the layout's");
        assert_eq!(d.description, "English (US, intl., with dead keys)");
        assert_eq!(describe(&reg, "us", "chr").short, "CHR");
        let d = describe(&reg, "zz", "");
        assert_eq!((d.short.as_str(), d.description.as_str()), ("ZZ", "zz"));
        assert_eq!(describe(&reg, "hu", "nope").description, "hu (nope)");
    }

    #[test]
    fn layout_and_variant_split_by_position_and_join_back() {
        assert!(split("", "").is_empty());
        let pairs = split("us, hu", ",102_qwerty_dot_dead");
        assert_eq!(
            pairs,
            vec![
                ("us".to_string(), String::new()),
                ("hu".to_string(), "102_qwerty_dot_dead".to_string())
            ]
        );
        assert_eq!(join(&pairs), ("us,hu".to_string(), ",102_qwerty_dot_dead".to_string()));
        let plain = split("us,hu", "");
        assert_eq!(join(&plain), ("us,hu".to_string(), String::new()));
        assert_eq!(join(&[]), (String::new(), String::new()));
    }

    #[test]
    fn the_installed_registry_knows_us_and_hu() {
        let reg = load("");
        if reg.is_empty() {
            return;
        }
        assert_eq!(describe(&reg, "us", "").short, "EN");
        assert_eq!(describe(&reg, "hu", "").description, "Hungarian");
    }
}
