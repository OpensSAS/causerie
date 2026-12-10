//! Lecture du format BSON, celui des fichiers `.bson` écrits par `mongodump` (une suite de
//! documents). Écrit à la main : seule la lecture est utile, pour l'import depuis Rocket.Chat.

use std::path::Path;

use tokio::io::{AsyncReadExt, BufReader};

#[derive(Debug, Clone)]
pub enum Bson {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    Str(String),
    /// Date : millisecondes depuis 1970.
    Date(i64),
    ObjectId([u8; 12]),
    Binary(Vec<u8>),
    Doc(Doc),
    Array(Vec<Bson>),
    /// Types sans usage ici (expressions régulières, code, horodatages internes…).
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct Doc(pub Vec<(String, Bson)>);

impl Bson {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Bson::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_doc(&self) -> Option<&Doc> {
        match self {
            Bson::Doc(d) => Some(d),
            _ => None,
        }
    }
    /// Identifiant : chaîne (Rocket.Chat) ou ObjectId (en hexadécimal).
    pub fn as_id(&self) -> Option<String> {
        match self {
            Bson::Str(s) => Some(s.clone()),
            Bson::ObjectId(b) => Some(hex::encode(b)),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Bson::Int(i) => Some(*i),
            Bson::Double(f) => Some(*f as i64),
            _ => None,
        }
    }
}

impl Doc {
    pub fn get(&self, key: &str) -> Option<&Bson> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Bson::as_str)
    }
    /// Texte non vide, sans espaces autour.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.str(key).map(str::trim).filter(|s| !s.is_empty())
    }
    pub fn doc(&self, key: &str) -> Option<&Doc> {
        self.get(key).and_then(Bson::as_doc)
    }
    pub fn arr(&self, key: &str) -> &[Bson] {
        match self.get(key) {
            Some(Bson::Array(a)) => a,
            _ => &[],
        }
    }
    pub fn id(&self, key: &str) -> Option<String> {
        self.get(key).and_then(Bson::as_id)
    }
    pub fn int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Bson::as_i64)
    }
    pub fn date(&self, key: &str) -> Option<i64> {
        match self.get(key) {
            Some(Bson::Date(d)) => Some(*d),
            _ => None,
        }
    }
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Bson::Bool(b)) => Some(*b),
            _ => None,
        }
    }
}

struct Cursor<'a> {
    b: &'a [u8],
    p: usize,
}

type R<T> = Result<T, String>;

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("document BSON tronqué")?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn i32(&mut self) -> R<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> R<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn cstr(&mut self) -> R<String> {
        let len = self.b[self.p..].iter().position(|c| *c == 0).ok_or("nom de champ BSON sans fin")?;
        let s = String::from_utf8_lossy(self.take(len)?).into_owned();
        self.p += 1;
        Ok(s)
    }
    fn string(&mut self) -> R<String> {
        let len = self.i32()?;
        if len < 1 {
            return Err("chaîne BSON invalide".into());
        }
        let bytes = self.take(len as usize)?;
        Ok(String::from_utf8_lossy(&bytes[..bytes.len() - 1]).into_owned())
    }

    fn doc(&mut self) -> R<Doc> {
        let start = self.p;
        let len = self.i32()?;
        if len < 5 || start + len as usize > self.b.len() {
            return Err("taille de document BSON invalide".into());
        }
        let end = start + len as usize;
        let mut fields = Vec::new();
        loop {
            let kind = self.u8()?;
            if kind == 0 {
                break;
            }
            let name = self.cstr()?;
            let value = self.value(kind)?;
            fields.push((name, value));
            if self.p > end {
                return Err("document BSON débordant".into());
            }
        }
        if self.p != end {
            return Err("document BSON mal terminé".into());
        }
        Ok(Doc(fields))
    }

    fn value(&mut self, kind: u8) -> R<Bson> {
        Ok(match kind {
            0x01 => Bson::Double(f64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            0x02 | 0x0D | 0x0E => Bson::Str(self.string()?),
            0x03 => Bson::Doc(self.doc()?),
            0x04 => Bson::Array(self.doc()?.0.into_iter().map(|(_, v)| v).collect()),
            0x05 => {
                let len = self.i32()?;
                if len < 0 {
                    return Err("binaire BSON invalide".into());
                }
                let subtype = self.u8()?;
                let mut data = self.take(len as usize)?;
                // Ancien sous-type 2 : la taille est répétée au début des données.
                if subtype == 2 && data.len() >= 4 {
                    data = &data[4..];
                }
                Bson::Binary(data.to_vec())
            }
            0x06 | 0x0A | 0x7F | 0xFF => Bson::Null,
            0x07 => Bson::ObjectId(self.take(12)?.try_into().unwrap()),
            0x08 => Bson::Bool(self.u8()? != 0),
            0x09 => Bson::Date(self.i64()?),
            0x0B => {
                self.cstr()?;
                self.cstr()?;
                Bson::Other
            }
            0x0C => {
                self.string()?;
                self.take(12)?;
                Bson::Other
            }
            0x0F => {
                let len = self.i32()?;
                if len < 4 {
                    return Err("code BSON invalide".into());
                }
                self.take(len as usize - 4)?;
                Bson::Other
            }
            0x10 => Bson::Int(self.i32()? as i64),
            0x11 => {
                self.take(8)?;
                Bson::Other
            }
            0x12 => Bson::Int(self.i64()?),
            0x13 => {
                self.take(16)?;
                Bson::Other
            }
            k => return Err(format!("type BSON inconnu ({k:#04x})")),
        })
    }
}

pub fn parse(bytes: &[u8]) -> R<Doc> {
    Cursor { b: bytes, p: 0 }.doc()
}

/// Lit un fichier `.bson` document par document, sans tout charger en mémoire.
pub struct Reader {
    r: BufReader<tokio::fs::File>,
}

impl Reader {
    pub async fn open(path: &Path) -> R<Reader> {
        let f = tokio::fs::File::open(path).await.map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Reader { r: BufReader::with_capacity(1 << 20, f) })
    }

    pub async fn next(&mut self) -> R<Option<Doc>> {
        let mut size = [0u8; 4];
        match self.r.read_exact(&mut size).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.to_string()),
        }
        let len = i32::from_le_bytes(size);
        if !(5..=64 * 1024 * 1024).contains(&len) {
            return Err("fichier BSON illisible".into());
        }
        let mut buf = vec![0u8; len as usize];
        buf[..4].copy_from_slice(&size);
        self.r.read_exact(&mut buf[4..]).await.map_err(|_| "fichier BSON tronqué".to_string())?;
        parse(&buf).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Petit encodeur, pour les tests seulement.
    fn enc(fields: &[(&str, u8, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, kind, value) in fields {
            body.push(*kind);
            body.extend_from_slice(name.as_bytes());
            body.push(0);
            body.extend_from_slice(value);
        }
        body.push(0);
        let mut out = ((body.len() + 4) as i32).to_le_bytes().to_vec();
        out.extend(body);
        out
    }
    fn s(v: &str) -> Vec<u8> {
        let mut out = ((v.len() + 1) as i32).to_le_bytes().to_vec();
        out.extend_from_slice(v.as_bytes());
        out.push(0);
        out
    }

    #[test]
    fn lecture() {
        let inner = enc(&[("address", 2, s("a@b.fr")), ("verified", 8, vec![1])]);
        let arr = enc(&[("0", 3, inner)]);
        let mut bin = 3i32.to_le_bytes().to_vec();
        bin.push(0);
        bin.extend_from_slice(b"xyz");
        let doc = enc(&[
            ("_id", 2, s("abc")),
            ("emails", 4, arr),
            ("ts", 9, 1_700_000_000_000i64.to_le_bytes().to_vec()),
            ("n", 16, 7i32.to_le_bytes().to_vec()),
            ("data", 5, bin),
            ("oid", 7, vec![1; 12]),
            ("nul", 10, vec![]),
        ]);
        let d = parse(&doc).unwrap();
        assert_eq!(d.str("_id"), Some("abc"));
        let email = d.arr("emails")[0].as_doc().unwrap();
        assert_eq!(email.str("address"), Some("a@b.fr"));
        assert_eq!(email.bool("verified"), Some(true));
        assert_eq!(d.date("ts"), Some(1_700_000_000_000));
        assert_eq!(d.int("n"), Some(7));
        assert!(matches!(d.get("data"), Some(Bson::Binary(b)) if b == b"xyz"));
        assert_eq!(d.id("oid").unwrap(), "01".repeat(12));
        assert!(parse(&doc[..doc.len() - 3]).is_err());
    }
}
