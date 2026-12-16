//! Extraction d'archives `.zip` et `.tar` sans dépendance, pour les imports (Mattermost, Matrix).
//!
//! - ZIP : entrées stockées ou compressées (« deflate », RFC 1951, décodeur écrit ici), grandes
//!   archives ZIP64, contrôle CRC-32 de chaque fichier ;
//! - TAR : formats ustar, GNU (noms longs) et pax.
//!
//! Tout est lu depuis le disque, fichier par fichier : la mémoire utilisée ne dépend pas de la
//! taille de l'archive. Les chemins sont nettoyés : rien n'est écrit hors du dossier de destination.

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

type R<T> = Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind {
    Zip,
    Tar,
    Json,
}

/// Nature d'un fichier déposé, d'après ses premiers octets.
pub fn kind_of(path: &Path) -> R<Kind> {
    let mut head = [0u8; 512];
    let mut f = File::open(path).map_err(e)?;
    let mut n = 0;
    while n < head.len() {
        match f.read(&mut head[n..]).map_err(e)? {
            0 => break,
            k => n += k,
        }
    }
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Kind::Zip);
    }
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    if text.iter().find(|b| !b.is_ascii_whitespace()).is_some_and(|b| *b == b'{' || *b == b'[') {
        return Ok(Kind::Json);
    }
    if head.len() == 512 && (&head[257..262] == b"ustar" || tar_checksum_ok(head)) {
        return Ok(Kind::Tar);
    }
    if head.starts_with(&[0x1f, 0x8b]) {
        return Err("Archive compressée en gzip (.tar.gz) : déposez plutôt le .zip d'origine ou un .tar non compressé".into());
    }
    Err("Fichier non reconnu : une archive .zip ou .tar est attendue".into())
}

/// Chemin relatif sûr : ni racine, ni lecteur, ni « .. ».
fn safe_relative(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains(':') || p.contains('\0') => return None,
            p => out.push(p),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Extrait dans `dest` les fichiers dont le chemin (avec des `/`) est accepté par `keep`.
/// Renvoie leurs chemins relatifs. `progress` reçoit le nombre d'octets écrits.
pub fn extract(path: &Path, dest: &Path, keep: &dyn Fn(&str) -> bool, progress: &dyn Fn(u64)) -> R<Vec<String>> {
    match kind_of(path)? {
        Kind::Zip => extract_zip(path, dest, keep, progress),
        Kind::Tar => extract_tar(path, dest, keep, progress),
        Kind::Json => Err("Ce fichier est un JSON, pas une archive".into()),
    }
}

fn create(dest: &Path, rel: &Path) -> R<BufWriter<File>> {
    let full = dest.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(e)?;
    }
    Ok(BufWriter::with_capacity(1 << 16, File::create(full).map_err(e)?))
}

/* TAR ------------------------------------------------------------------------------- */

fn tar_checksum_ok(h: &[u8]) -> bool {
    let stored = std::str::from_utf8(&h[148..156]).ok().and_then(|s| u32::from_str_radix(s.trim_matches(|c: char| c == '\0' || c == ' '), 8).ok());
    let sum: u32 = h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { *b as u32 }).sum();
    stored == Some(sum)
}

fn tar_size(field: &[u8]) -> R<u64> {
    // Très gros fichiers (GNU) : taille en binaire, premier octet à 0x80.
    if field[0] & 0x80 != 0 {
        return Ok(field[4..].iter().fold(0u64, |acc, b| (acc << 8) | *b as u64));
    }
    let text = String::from_utf8_lossy(field);
    let text = text.trim_matches(|c: char| c == '\0' || c == ' ');
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| "Archive .tar illisible (taille d'un fichier)".to_string())
}

fn extract_tar(path: &Path, dest: &Path, keep: &dyn Fn(&str) -> bool, progress: &dyn Fn(u64)) -> R<Vec<String>> {
    let mut r = BufReader::with_capacity(1 << 16, File::open(path).map_err(e)?);
    let mut out = Vec::new();
    let mut long_name: Option<String> = None;
    let mut written = 0u64;
    let field = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).to_string();
    loop {
        let mut h = [0u8; 512];
        match r.read_exact(&mut h) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(e(err)),
        }
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let size = tar_size(&h[124..136])?;
        let padded = size.div_ceil(512) * 512;
        let kind = h[156];
        match kind {
            // Nom long (GNU) ou en-tête pax : décrit l'entrée suivante.
            b'L' | b'x' => {
                if size > 1 << 20 {
                    return Err("Archive .tar illisible (en-tête trop long)".into());
                }
                let mut data = vec![0u8; padded as usize];
                r.read_exact(&mut data).map_err(|_| "Archive .tar tronquée".to_string())?;
                data.truncate(size as usize);
                if kind == b'L' {
                    long_name = Some(field(&data));
                } else if let Some(p) = pax_path(&data) {
                    long_name = Some(p);
                }
            }
            b'0' | 0 | b'7' => {
                let mut name = field(&h[0..100]);
                let prefix = field(&h[345..500]);
                if &h[257..262] == b"ustar" && !prefix.is_empty() {
                    name = format!("{prefix}/{name}");
                }
                let name = long_name.take().unwrap_or(name).replace('\\', "/");
                let name = name.trim_start_matches("./").to_string();
                match safe_relative(&name).filter(|_| !name.ends_with('/') && keep(&name)) {
                    Some(rel) => {
                        let mut w = create(dest, &rel)?;
                        let copied = std::io::copy(&mut (&mut r).take(size), &mut w).map_err(e)?;
                        if copied != size {
                            return Err("Archive .tar tronquée".into());
                        }
                        w.flush().map_err(e)?;
                        std::io::copy(&mut (&mut r).take(padded - size), &mut std::io::sink()).map_err(e)?;
                        written += size;
                        progress(written);
                        out.push(name);
                    }
                    None => {
                        std::io::copy(&mut (&mut r).take(padded), &mut std::io::sink()).map_err(e)?;
                    }
                }
            }
            _ => {
                long_name = None;
                std::io::copy(&mut (&mut r).take(padded), &mut std::io::sink()).map_err(e)?;
            }
        }
    }
    Ok(out)
}

/// Champ `path` d'un en-tête pax (« 30 path=dossier/fichier\n »).
fn pax_path(data: &[u8]) -> Option<String> {
    let mut rest = data;
    while !rest.is_empty() {
        let space = rest.iter().position(|b| *b == b' ')?;
        let len: usize = std::str::from_utf8(&rest[..space]).ok()?.parse().ok()?;
        if len <= space + 1 || len > rest.len() {
            return None;
        }
        let record = &rest[space + 1..len - 1];
        if let Some(value) = record.strip_prefix(b"path=") {
            return Some(String::from_utf8_lossy(value).to_string());
        }
        rest = &rest[len..];
    }
    None
}

/* ZIP ------------------------------------------------------------------------------- */

fn u16_at(b: &[u8], at: usize) -> u64 {
    u16::from_le_bytes([b[at], b[at + 1]]) as u64
}
fn u32_at(b: &[u8], at: usize) -> u64 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as u64
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 octets"))
}

struct Entry {
    name: String,
    method: u64,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
}

fn zip_entries(f: &mut File) -> R<Vec<Entry>> {
    const BAD: &str = "Archive .zip illisible";
    let len = f.metadata().map_err(e)?.len();
    let tail_len = len.min(66_000);
    f.seek(SeekFrom::Start(len - tail_len)).map_err(e)?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail).map_err(e)?;
    let eocd = (0..tail.len().saturating_sub(21)).rev().find(|i| tail[*i..].starts_with(b"PK\x05\x06")).ok_or(BAD)?;
    let (mut count, mut cd_size, mut cd_offset) = (u16_at(&tail, eocd + 10), u32_at(&tail, eocd + 12), u32_at(&tail, eocd + 16));
    if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        // ZIP64 : le vrai répertoire est décrit juste avant.
        let loc = eocd.checked_sub(20).filter(|l| tail[*l..].starts_with(b"PK\x06\x07")).ok_or(BAD)?;
        let at = u64_at(&tail, loc + 8);
        let mut rec = [0u8; 56];
        f.seek(SeekFrom::Start(at)).map_err(e)?;
        f.read_exact(&mut rec).map_err(|_| BAD)?;
        if !rec.starts_with(b"PK\x06\x06") {
            return Err(BAD.into());
        }
        (count, cd_size, cd_offset) = (u64_at(&rec, 32), u64_at(&rec, 40), u64_at(&rec, 48));
    }
    if cd_size > 512 << 20 || cd_offset.checked_add(cd_size).is_none_or(|end| end > len) {
        return Err(BAD.into());
    }
    let mut cd = vec![0u8; cd_size as usize];
    f.seek(SeekFrom::Start(cd_offset)).map_err(e)?;
    f.read_exact(&mut cd).map_err(|_| BAD)?;
    let mut out = Vec::new();
    let mut at = 0usize;
    for _ in 0..count {
        if at + 46 > cd.len() || !cd[at..].starts_with(b"PK\x01\x02") {
            return Err(BAD.into());
        }
        let flags = u16_at(&cd, at + 8);
        let (n, m, k) = (u16_at(&cd, at + 28) as usize, u16_at(&cd, at + 30) as usize, u16_at(&cd, at + 32) as usize);
        if at + 46 + n + m + k > cd.len() {
            return Err(BAD.into());
        }
        let mut entry = Entry {
            name: String::from_utf8_lossy(&cd[at + 46..at + 46 + n]).replace('\\', "/"),
            method: u16_at(&cd, at + 10),
            crc: u32_at(&cd, at + 16) as u32,
            compressed: u32_at(&cd, at + 20),
            size: u32_at(&cd, at + 24),
            offset: u32_at(&cd, at + 42),
        };
        // Champ ZIP64 : les valeurs qui débordent, dans l'ordre taille, taille compressée, position.
        let extra = &cd[at + 46 + n..at + 46 + n + m];
        let mut x = 0;
        while x + 4 <= extra.len() {
            let (id, sz) = (u16_at(extra, x), u16_at(extra, x + 2) as usize);
            if id == 1 && x + 4 + sz <= extra.len() {
                let mut p = x + 4;
                for value in [&mut entry.size, &mut entry.compressed, &mut entry.offset] {
                    if *value == 0xFFFF_FFFF && p + 8 <= x + 4 + sz {
                        *value = u64_at(extra, p);
                        p += 8;
                    }
                }
            }
            x += 4 + sz;
        }
        if flags & 1 != 0 {
            return Err("Archive .zip protégée par mot de passe : non prise en charge".into());
        }
        out.push(entry);
        at += 46 + n + m + k;
    }
    Ok(out)
}

fn extract_zip(path: &Path, dest: &Path, keep: &dyn Fn(&str) -> bool, progress: &dyn Fn(u64)) -> R<Vec<String>> {
    let mut f = File::open(path).map_err(e)?;
    let entries = zip_entries(&mut f)?;
    let mut out = Vec::new();
    let mut written = 0u64;
    for entry in entries {
        if entry.name.ends_with('/') || !keep(&entry.name) {
            continue;
        }
        let Some(rel) = safe_relative(&entry.name) else { continue };
        let mut local = [0u8; 30];
        f.seek(SeekFrom::Start(entry.offset)).map_err(e)?;
        f.read_exact(&mut local).map_err(|_| "Archive .zip tronquée".to_string())?;
        if !local.starts_with(b"PK\x03\x04") {
            return Err("Archive .zip illisible".into());
        }
        let skip = u16_at(&local, 26) + u16_at(&local, 28);
        f.seek(SeekFrom::Current(skip as i64)).map_err(e)?;
        let mut w = create(dest, &rel)?;
        let mut input = BufReader::with_capacity(1 << 16, (&mut f).take(entry.compressed));
        let (size, crc) = match entry.method {
            0 => {
                let mut crc = Crc::new();
                let mut buf = vec![0u8; 1 << 16];
                let mut total = 0u64;
                loop {
                    let n = input.read(&mut buf).map_err(e)?;
                    if n == 0 {
                        break;
                    }
                    crc.update(&buf[..n]);
                    w.write_all(&buf[..n]).map_err(e)?;
                    total += n as u64;
                }
                (total, crc.finish())
            }
            8 => inflate(&mut input, &mut w).map_err(|err| format!("{} : {err}", entry.name))?,
            other => return Err(format!("Archive .zip : compression non prise en charge (méthode {other}) pour {}", entry.name)),
        };
        w.flush().map_err(e)?;
        if size != entry.size || crc != entry.crc {
            return Err(format!("Archive .zip abîmée : {} ne correspond pas à son empreinte", entry.name));
        }
        written += size;
        progress(written);
        out.push(entry.name);
    }
    Ok(out)
}

/* CRC-32 ---------------------------------------------------------------------------- */

static CRC_TABLE: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    table
});

struct Crc(u32);

impl Crc {
    fn new() -> Self {
        Crc(0xFFFF_FFFF)
    }
    fn update(&mut self, data: &[u8]) {
        let table = &*CRC_TABLE;
        let mut c = self.0;
        for b in data {
            c = table[((c ^ *b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
        self.0 = c;
    }
    fn finish(&self) -> u32 {
        self.0 ^ 0xFFFF_FFFF
    }
}

/* Deflate (RFC 1951) ---------------------------------------------------------------- */

const WINDOW: usize = 32_768;

struct Inflater<'a, I: Read, W: Write> {
    input: &'a mut I,
    out: &'a mut W,
    bit_buf: u32,
    bit_count: u32,
    window: Vec<u8>,
    /// Octets produits depuis le début.
    total: u64,
    /// Début, dans la fenêtre, de ce qui n'est pas encore écrit.
    pending: usize,
    crc: Crc,
}

struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Huffman {
    /// Table de décodage à partir des longueurs de code. Renvoie aussi le nombre de codes inutilisés
    /// (négatif : longueurs incohérentes).
    fn new(lengths: &[u16]) -> (Self, i32) {
        let mut h = Huffman { count: [0; 16], symbol: vec![0; lengths.len()] };
        for l in lengths {
            h.count[*l as usize] += 1;
        }
        if h.count[0] as usize == lengths.len() {
            return (h, 0);
        }
        let mut left = 1i32;
        for len in 1..16 {
            left <<= 1;
            left -= h.count[len] as i32;
            if left < 0 {
                return (h, left);
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + h.count[len];
        }
        for (sym, l) in lengths.iter().enumerate() {
            if *l != 0 {
                h.symbol[offs[*l as usize] as usize] = sym as u16;
                offs[*l as usize] += 1;
            }
        }
        (h, left)
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u32; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u32; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const BAD_DATA: &str = "données compressées illisibles";

impl<I: Read, W: Write> Inflater<'_, I, W> {
    fn byte(&mut self) -> R<u8> {
        let mut b = [0u8; 1];
        self.input.read_exact(&mut b).map_err(|_| "données compressées tronquées".to_string())?;
        Ok(b[0])
    }

    fn bits(&mut self, need: u32) -> R<u32> {
        let mut value = self.bit_buf;
        while self.bit_count < need {
            value |= (self.byte()? as u32) << self.bit_count;
            self.bit_count += 8;
        }
        self.bit_buf = value >> need;
        self.bit_count -= need;
        Ok(value & ((1u32 << need) - 1))
    }

    fn decode(&mut self, h: &Huffman) -> R<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= self.bits(1)? as i32;
            let count = h.count[len] as i32;
            if code - count < first {
                return Ok(h.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(BAD_DATA.into())
    }

    fn flush(&mut self, upto: usize) -> R<()> {
        let chunk = &self.window[self.pending..upto];
        self.crc.update(chunk);
        self.out.write_all(chunk).map_err(e)?;
        self.pending = if upto == WINDOW { 0 } else { upto };
        Ok(())
    }

    fn put(&mut self, b: u8) -> R<()> {
        let at = (self.total % WINDOW as u64) as usize;
        self.window[at] = b;
        self.total += 1;
        if at + 1 == WINDOW {
            self.flush(WINDOW)?;
        }
        Ok(())
    }

    fn stored(&mut self) -> R<()> {
        self.bit_buf = 0;
        self.bit_count = 0;
        let len = self.byte()? as u16 | (self.byte()? as u16) << 8;
        let nlen = self.byte()? as u16 | (self.byte()? as u16) << 8;
        if len != !nlen {
            return Err(BAD_DATA.into());
        }
        for _ in 0..len {
            let b = self.byte()?;
            self.put(b)?;
        }
        Ok(())
    }

    fn codes(&mut self, lens: &Huffman, dists: &Huffman) -> R<()> {
        loop {
            let symbol = self.decode(lens)? as usize;
            match symbol {
                0..=255 => self.put(symbol as u8)?,
                256 => return Ok(()),
                _ => {
                    let s = symbol - 257;
                    if s >= 29 {
                        return Err(BAD_DATA.into());
                    }
                    let len = LEN_BASE[s] as u32 + self.bits(LEN_EXTRA[s])?;
                    let d = self.decode(dists)? as usize;
                    if d >= 30 {
                        return Err(BAD_DATA.into());
                    }
                    let dist = DIST_BASE[d] as u64 + self.bits(DIST_EXTRA[d])? as u64;
                    if dist > self.total {
                        return Err(BAD_DATA.into());
                    }
                    for _ in 0..len {
                        let b = self.window[((self.total - dist) % WINDOW as u64) as usize];
                        self.put(b)?;
                    }
                }
            }
        }
    }

    fn fixed(&mut self) -> R<()> {
        let mut lengths = [0u16; 288];
        for (i, l) in lengths.iter_mut().enumerate() {
            *l = match i {
                0..=143 => 8,
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        let (lens, _) = Huffman::new(&lengths);
        let (dists, _) = Huffman::new(&[5u16; 30]);
        self.codes(&lens, &dists)
    }

    fn dynamic(&mut self) -> R<()> {
        const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let nlen = self.bits(5)? as usize + 257;
        let ndist = self.bits(5)? as usize + 1;
        let ncode = self.bits(4)? as usize + 4;
        if nlen > 286 || ndist > 30 {
            return Err(BAD_DATA.into());
        }
        let mut lengths = [0u16; 320];
        for slot in ORDER.iter().take(ncode) {
            lengths[*slot] = self.bits(3)? as u16;
        }
        let (code_lens, left) = Huffman::new(&lengths[..19]);
        if left != 0 {
            return Err(BAD_DATA.into());
        }
        let mut lengths = [0u16; 320];
        let mut index = 0;
        while index < nlen + ndist {
            let symbol = self.decode(&code_lens)?;
            if symbol < 16 {
                lengths[index] = symbol;
                index += 1;
                continue;
            }
            let (value, repeat) = match symbol {
                16 => {
                    if index == 0 {
                        return Err(BAD_DATA.into());
                    }
                    (lengths[index - 1], 3 + self.bits(2)? as usize)
                }
                17 => (0, 3 + self.bits(3)? as usize),
                _ => (0, 11 + self.bits(7)? as usize),
            };
            if index + repeat > nlen + ndist {
                return Err(BAD_DATA.into());
            }
            lengths[index..index + repeat].fill(value);
            index += repeat;
        }
        if lengths[256] == 0 {
            return Err(BAD_DATA.into());
        }
        let (lens, left) = Huffman::new(&lengths[..nlen]);
        if left < 0 || (left > 0 && nlen - lens.count[0] as usize != 1) {
            return Err(BAD_DATA.into());
        }
        let (dists, left) = Huffman::new(&lengths[nlen..nlen + ndist]);
        if left < 0 || (left > 0 && ndist - dists.count[0] as usize != 1) {
            return Err(BAD_DATA.into());
        }
        self.codes(&lens, &dists)
    }
}

/// Décompresse un flux « deflate » vers `out`. Renvoie (taille, CRC-32) des données produites.
pub fn inflate<I: Read, W: Write>(input: &mut I, out: &mut W) -> R<(u64, u32)> {
    let mut s = Inflater { input, out, bit_buf: 0, bit_count: 0, window: vec![0u8; WINDOW], total: 0, pending: 0, crc: Crc::new() };
    loop {
        let last = s.bits(1)?;
        match s.bits(2)? {
            0 => s.stored()?,
            1 => s.fixed()?,
            2 => s.dynamic()?,
            _ => return Err(BAD_DATA.into()),
        }
        if last == 1 {
            break;
        }
    }
    let end = (s.total % WINDOW as u64) as usize;
    if end != s.pending {
        s.flush(end)?;
    }
    Ok((s.total, s.crc.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc() {
        let mut c = Crc::new();
        c.update(b"123456789");
        assert_eq!(c.finish(), 0xCBF4_3926);
    }

    #[test]
    fn deflate_fixe_et_stocke() {
        // « hello hello hello hello\n » compressé par zlib (bloc à codes fixes, avec une répétition).
        let data = [0xCBu8, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x27, 0xB9, 0x00];
        let mut out = Vec::new();
        let (n, _) = inflate(&mut &data[..], &mut out).unwrap();
        assert_eq!(out, b"hello hello hello hello\n");
        assert_eq!(n, 24);
        // Bloc stocké.
        let data = [0x01u8, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c'];
        let mut out = Vec::new();
        inflate(&mut &data[..], &mut out).unwrap();
        assert_eq!(out, b"abc");
    }

    #[test]
    fn deflate_dynamique() {
        // Texte répétitif suivi de tous les octets, compressé par zlib (codes de Huffman dynamiques).
        let data: [u8; 328] = [0x73, 0x4E, 0x2C, 0x2D, 0x4E, 0x2D, 0xCA, 0x4C, 0x55, 0xC8, 0xCC, 0x2D, 0xC8, 0x2F, 0x2A, 0x49, 0x55, 0xF0, 0x4D, 0x2C, 0x29, 0x49, 0x2D, 0xCA, 0xCD, 0x2F, 0x2E, 0x51, 0x48, 0x2D, 0x01, 0xF1, 0x8A, 0x32, 0x2B, 0xF4, 0x14, 0x9C, 0x47, 0x95, 0x8D, 0x2A, 0x1B, 0x55, 0x36, 0xAA, 0x6C, 0x54, 0xD9, 0xC8, 0x50, 0xC6, 0xC0, 0xC8, 0xC4, 0xCC, 0xC2, 0xCA, 0xC6, 0xCE, 0xC1, 0xC9, 0xC5, 0xCD, 0xC3, 0xCB, 0xC7, 0x2F, 0x20, 0x28, 0x24, 0x2C, 0x22, 0x2A, 0x26, 0x2E, 0x21, 0x29, 0x25, 0x2D, 0x23, 0x2B, 0x27, 0xAF, 0xA0, 0xA8, 0xA4, 0xAC, 0xA2, 0xAA, 0xA6, 0xAE, 0xA1, 0xA9, 0xA5, 0xAD, 0xA3, 0xAB, 0xA7, 0x6F, 0x60, 0x68, 0x64, 0x6C, 0x62, 0x6A, 0x66, 0x6E, 0x61, 0x69, 0x65, 0x6D, 0x63, 0x6B, 0x67, 0xEF, 0xE0, 0xE8, 0xE4, 0xEC, 0xE2, 0xEA, 0xE6, 0xEE, 0xE1, 0xE9, 0xE5, 0xED, 0xE3, 0xEB, 0xE7, 0x1F, 0x10, 0x18, 0x14, 0x1C, 0x12, 0x1A, 0x16, 0x1E, 0x11, 0x19, 0x15, 0x1D, 0x13, 0x1B, 0x17, 0x9F, 0x90, 0x98, 0x94, 0x9C, 0x92, 0x9A, 0x96, 0x9E, 0x91, 0x99, 0x95, 0x9D, 0x93, 0x9B, 0x97, 0x5F, 0x50, 0x58, 0x54, 0x5C, 0x52, 0x5A, 0x56, 0x5E, 0x51, 0x59, 0x55, 0x5D, 0x53, 0x5B, 0x57, 0xDF, 0xD0, 0xD8, 0xD4, 0xDC, 0xD2, 0xDA, 0xD6, 0xDE, 0xD1, 0xD9, 0xD5, 0xDD, 0xD3, 0xDB, 0xD7, 0x3F, 0x61, 0xE2, 0xA4, 0xC9, 0x53, 0xA6, 0x4E, 0x9B, 0x3E, 0x63, 0xE6, 0xAC, 0xD9, 0x73, 0xE6, 0xCE, 0x9B, 0xBF, 0x60, 0xE1, 0xA2, 0xC5, 0x4B, 0x96, 0x2E, 0x5B, 0xBE, 0x62, 0xE5, 0xAA, 0xD5, 0x6B, 0xD6, 0xAE, 0x5B, 0xBF, 0x61, 0xE3, 0xA6, 0xCD, 0x5B, 0xB6, 0x6E, 0xDB, 0xBE, 0x63, 0xE7, 0xAE, 0xDD, 0x7B, 0xF6, 0xEE, 0xDB, 0x7F, 0xE0, 0xE0, 0xA1, 0xC3, 0x47, 0x8E, 0x1E, 0x3B, 0x7E, 0xE2, 0xE4, 0xA9, 0xD3, 0x67, 0xCE, 0x9E, 0x3B, 0x7F, 0xE1, 0xE2, 0xA5, 0xCB, 0x57, 0xAE, 0x5E, 0xBB, 0x7E, 0xE3, 0xE6, 0xAD, 0xDB, 0x77, 0xEE, 0xDE, 0xBB, 0xFF, 0xE0, 0xE1, 0xA3, 0xC7, 0x4F, 0x9E, 0x3E, 0x7B, 0xFE, 0xE2, 0xE5, 0xAB, 0xD7, 0x6F, 0xDE, 0xBE, 0x7B, 0xFF, 0xE1, 0xE3, 0xA7, 0xCF, 0x5F, 0xBE, 0x7E, 0xFB, 0xFE, 0xE3, 0xE7, 0xAF, 0xDF, 0x7F, 0xFE, 0xFE, 0xFB, 0x3F, 0xEA, 0xFF, 0x91, 0xED, 0x7F, 0x00];
        let mut expected = b"Causerie importe Mattermost et Matrix. ".repeat(40);
        for _ in 0..3 {
            expected.extend(0..=255u8);
        }
        let mut out = Vec::new();
        let (n, crc) = inflate(&mut &data[..], &mut out).unwrap();
        assert_eq!(out, expected);
        assert_eq!((n, crc), (2328, 0x46C1BFB4));
    }

    #[test]
    fn chemins() {
        assert_eq!(safe_relative("a/b.txt"), Some(PathBuf::from("a").join("b.txt")));
        assert_eq!(safe_relative("./a//b"), Some(PathBuf::from("a").join("b")));
        assert_eq!(safe_relative("../etc/passwd"), None);
        assert_eq!(safe_relative("C:/x"), None);
        assert_eq!(safe_relative("a\\..\\b"), None);
        assert_eq!(pax_path(b"18 path=dossier/x\n").as_deref(), Some("dossier/x"));
    }
}
