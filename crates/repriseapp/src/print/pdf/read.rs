//! A reader for the PDFs [`super::Writer`] writes, for tests: objects, streams, and each text
//! page's runs read back through their ToUnicode maps.

use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::Read;

pub struct Pdf {
    objects: HashMap<usize, (String, Vec<u8>)>,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

impl Pdf {
    pub fn parse(pdf: &[u8]) -> Pdf {
        let mut objects = HashMap::new();
        let mut at = 0;
        while let Some(o) = find(&pdf[at..], b" 0 obj\n") {
            let line = pdf[..at + o].iter().rposition(|&b| b == b'\n').unwrap() + 1;
            let id: usize = std::str::from_utf8(&pdf[line..at + o])
                .unwrap()
                .parse()
                .unwrap();
            let body = at + o + 7;
            let end = body + find(&pdf[body..], b"\nendobj\n").unwrap();
            let (dict, data) = match find(&pdf[body..end], b"\nstream\n") {
                Some(s) => {
                    let dict = String::from_utf8_lossy(&pdf[body..body + s]).into_owned();
                    let raw = &pdf[body + s + 8..end - b"\nendstream".len()];
                    let data = match dict.contains("/FlateDecode") {
                        true => {
                            let mut got = Vec::new();
                            ZlibDecoder::new(raw).read_to_end(&mut got).unwrap();
                            got
                        }
                        false => raw.to_vec(),
                    };
                    (dict, data)
                }
                None => (
                    String::from_utf8_lossy(&pdf[body..end]).into_owned(),
                    Vec::new(),
                ),
            };
            objects.insert(id, (dict, data));
            at = end;
        }
        Pdf { objects }
    }

    pub fn dict(&self, id: usize) -> &str {
        &self.objects[&id].0
    }

    pub fn data(&self, id: usize) -> &[u8] {
        &self.objects[&id].1
    }

    /// The object `key` names in `dict` as `key N 0 R` or `key [N 0 R]`.
    pub fn reference(dict: &str, key: &str) -> Option<usize> {
        let rest = &dict[dict.find(&format!("{key} "))? + key.len() + 1..];
        rest.split_whitespace()
            .next()?
            .trim_start_matches('[')
            .parse()
            .ok()
    }

    pub fn pages(&self) -> Vec<usize> {
        let tree = self.dict(2);
        let kids = &tree[tree.find("/Kids [").unwrap() + 7..];
        let kids = &kids[..kids.find(']').unwrap()];
        kids.split(" 0 R")
            .filter_map(|k| k.trim().parse().ok())
            .collect()
    }

    /// The fonts page `page` names, by resource name.
    pub fn fonts(&self, page: usize) -> HashMap<String, usize> {
        let dict = self.dict(page);
        let Some(at) = dict.find("/Font << ") else {
            return HashMap::new();
        };
        let fonts = &dict[at + 9..];
        let fonts = &fonts[..fonts.find(">>").unwrap()];
        let words: Vec<&str> = fonts.split_whitespace().collect();
        words
            .chunks(4)
            .map(|w| {
                (
                    w[0].trim_start_matches('/').to_string(),
                    w[1].parse().unwrap(),
                )
            })
            .collect()
    }

    /// The ToUnicode map of font `font`.
    pub fn to_unicode(&self, font: usize) -> HashMap<u16, String> {
        let cmap = Pdf::reference(self.dict(font), "/ToUnicode").unwrap();
        let text = String::from_utf8_lossy(self.data(cmap)).into_owned();
        let mut map = HashMap::new();
        let mut on = false;
        for line in text.lines() {
            match line {
                l if l.ends_with("beginbfchar") => on = true,
                "endbfchar" => on = false,
                l if on => {
                    let (cid, utf16) = l.split_once(' ').unwrap();
                    let hex = |s: &str| s.trim_matches(|c| c == '<' || c == '>').to_string();
                    let cid = u16::from_str_radix(&hex(cid), 16).unwrap();
                    let units: Vec<u16> = (hex(utf16).as_bytes().chunks(4))
                        .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
                        .collect();
                    map.insert(cid, String::from_utf16(&units).unwrap());
                }
                _ => {}
            }
        }
        map
    }

    /// Page `page`'s content stream, as text.
    pub fn content(&self, page: usize) -> String {
        let contents = Pdf::reference(self.dict(page), "/Contents").unwrap();
        String::from_utf8_lossy(self.data(contents)).into_owned()
    }

    /// The text of each run (`BT` to `ET`) on page `page`, read through its fonts' maps.
    pub fn runs(&self, page: usize) -> Vec<String> {
        let maps: HashMap<String, HashMap<u16, String>> = (self.fonts(page).into_iter())
            .map(|(name, id)| (name, self.to_unicode(id)))
            .collect();
        let mut runs = Vec::new();
        let mut map = None;
        for line in self.content(page).lines() {
            if line.ends_with(" BT") {
                runs.push(String::new());
            } else if line.contains(" Tf ") {
                map = maps.get(line.split(' ').next().unwrap().trim_start_matches('/'));
            } else if let Some(span) = line.strip_prefix("/Span << /ActualText <FEFF") {
                let hex = &span[..span.find('>').unwrap()];
                let units: Vec<u16> = (hex.as_bytes().chunks(4))
                    .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
                    .collect();
                runs.last_mut()
                    .unwrap()
                    .push_str(&String::from_utf16(&units).unwrap());
            } else if let Some(tj) = line.strip_suffix(" TJ") {
                let run = runs.last_mut().unwrap();
                for code in tj.split('<').skip(1) {
                    let cid = u16::from_str_radix(&code[..code.find('>').unwrap()], 16).unwrap();
                    run.push_str(map.unwrap().get(&cid).map_or("\u{fffd}", |s| s));
                }
            }
        }
        runs
    }
}
