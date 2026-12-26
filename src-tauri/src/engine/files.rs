//! Pictures on disk. A picture is written under a temporary name and then renamed, so a file with its real name is whole.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use super::types::Reference;
use super::{err, Result};

pub const ORIGINALS: &str = "Originals";
const THUMB_SIDE: u32 = 720;
/// A reference is sent with every picture, so a very large one is kept at this size.
const REFERENCE_SIDE: u32 = 3072;
const REFERENCE_BYTES: usize = 6 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Saved {
    pub path: String,
    pub thumb: Option<String>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub enum SaveError {
    NotAPicture,
    Disk(io::Error),
}

fn format_of(bytes: &[u8]) -> Option<(ImageFormat, &'static str, &'static str)> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some((ImageFormat::Jpeg, "jpg", "image/jpeg")),
        ImageFormat::Png => Some((ImageFormat::Png, "png", "image/png")),
        ImageFormat::WebP => Some((ImageFormat::WebP, "webp", "image/webp")),
        _ => None,
    }
}

/// Room for the longest 4K shape and for photos from a large camera, and not for a small file that unpacks to gigabytes.
const MOST_SIDE: u32 = 16_384;
const MOST_MEMORY: u64 = 320 * 1024 * 1024;
const MOST_FILE: u64 = 100 * 1024 * 1024;

/// Decodes with the camera's rotation applied.
fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST_SIDE);
    limits.max_image_height = Some(MOST_SIDE);
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    limits.check_dimensions(width, height).ok()?;
    limits.reserve(decoder.total_bytes()).ok()?;
    let turn = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turn);
    Some(picture)
}

fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let part = dir.join(format!(".{}.part", path.file_name().unwrap_or_default().to_string_lossy()));
    let written = File::create(&part).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|()| fs::rename(&part, path)) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    Ok(())
}

fn write_thumb(picture: &DynamicImage, path: &Path) -> Option<String> {
    let small = if picture.width().max(picture.height()) > THUMB_SIDE { picture.thumbnail(THUMB_SIDE, THUMB_SIDE) } else { picture.clone() };
    let mut out = io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84).encode_image(&small.to_rgb8()).ok()?;
    write_whole(path, out.get_ref()).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// Writes one picture as `<folder>/Originals/<id>.<ext>`, with a small one in `thumbs`. It was paid for, so the file is
/// kept even when it cannot be opened.
pub fn save_picture(folder: &str, thumbs: &Path, id: &str, bytes: &[u8]) -> std::result::Result<Saved, SaveError> {
    let ext = image::guess_format(bytes).ok().and_then(|f| f.extensions_str().first().copied()).unwrap_or("bin");
    let path = Path::new(folder).join(ORIGINALS).join(format!("{id}.{ext}"));
    write_whole(&path, bytes).map_err(SaveError::Disk)?;
    format_of(bytes).ok_or(SaveError::NotAPicture)?;
    let picture = decode(bytes).ok_or(SaveError::NotAPicture)?;
    Ok(Saved { path: path.to_string_lossy().into_owned(), thumb: write_thumb(&picture, &thumbs.join(format!("{id}.jpg"))), width: picture.width(), height: picture.height() })
}

/// The picture for this id, when it was written but the app closed before it could say so.
pub fn find_saved(folder: &str, thumbs: &Path, id: &str) -> Option<Saved> {
    for ext in ["jpg", "png", "webp"] {
        let path = Path::new(folder).join(ORIGINALS).join(format!("{id}.{ext}"));
        let Ok(bytes) = fs::read(&path) else { continue };
        let picture = decode(&bytes)?;
        return Some(Saved { path: path.to_string_lossy().into_owned(), thumb: write_thumb(&picture, &thumbs.join(format!("{id}.jpg"))), width: picture.width(), height: picture.height() });
    }
    None
}

pub fn can_write(folder: &str) -> bool {
    let dir = Path::new(folder).join(ORIGINALS);
    let probe = dir.join(".nana-studio-check");
    let ok = fs::create_dir_all(&dir).is_ok() && fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

fn is_heic(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp") && matches!(bytes.get(8..12), Some(b"heic" | b"heix" | b"heim" | b"heis" | b"mif1"))
}

/// macOS reads HEIC and the image crate does not. The colors become sRGB, because the profile is not kept later.
/// The rotation stays a tag, which `decode` applies.
fn heic_to_jpeg(source: &Path, dir: &Path) -> Option<Vec<u8>> {
    fs::create_dir_all(dir).ok()?;
    let part = dir.join(format!(".{}.part.jpg", uuid::Uuid::new_v4()));
    let done = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-s", "formatOptions", "100", "--matchTo", "/System/Library/ColorSync/Profiles/sRGB Profile.icc"])
        .arg(source.canonicalize().ok()?)
        .arg("--out")
        .arg(&part)
        .output();
    let bytes = done.ok().filter(|o| o.status.success()).and_then(|_| fs::read(&part).ok());
    let _ = fs::remove_file(&part);
    bytes
}

/// A copy to send with requests. The same picture added twice is one reference.
pub fn add_reference(data_dir: &Path, source: &Path, name: &str) -> Result<Reference> {
    let unreadable = || err("bad_reference", format!("{} could not be opened as a picture. Use a JPEG, PNG, WebP or HEIC file.", super::rules::quoted(name)));
    let about = fs::metadata(source).map_err(|_| unreadable())?;
    if !about.is_file() {
        return Err(unreadable());
    }
    if about.len() > MOST_FILE {
        return Err(err("bad_reference", format!("{} is larger than 100 MB. Use a smaller picture.", super::rules::quoted(name))));
    }
    let bytes = fs::read(source).map_err(|_| unreadable())?;
    let id: String = Sha256::digest(&bytes).iter().take(16).map(|b| format!("{b:02x}")).collect();
    let dir = data_dir.join("references");
    let heic = is_heic(&bytes);
    let bytes = if heic { heic_to_jpeg(source, &dir).ok_or_else(unreadable)? } else { bytes };
    let (_, mut ext, _) = format_of(&bytes).ok_or_else(unreadable)?;
    let picture = decode(&bytes).ok_or_else(unreadable)?;
    let mut keep = bytes;
    // A converted photo still has where it was taken inside. Writing it again leaves that out.
    if heic || keep.len() > REFERENCE_BYTES || picture.width().max(picture.height()) > REFERENCE_SIDE {
        keep = as_jpeg(&picture).ok_or_else(unreadable)?;
        ext = "jpg";
    }
    let path = dir.join(format!("{id}.{ext}"));
    let failed = |_| err("disk", "The reference picture could not be saved. Check that there is free space on this Mac.");
    write_whole(&path, &keep).map_err(failed)?;
    let thumb = write_thumb(&picture, &dir.join(format!("{id}.small.jpg"))).unwrap_or_else(|| path.to_string_lossy().into_owned());
    Ok(Reference { id, name: name.into(), path: path.to_string_lossy().into_owned(), thumb })
}

fn as_jpeg(picture: &DynamicImage) -> Option<Vec<u8>> {
    let small = if picture.width().max(picture.height()) > REFERENCE_SIDE { picture.resize(REFERENCE_SIDE, REFERENCE_SIDE, image::imageops::FilterType::Triangle) } else { picture.clone() };
    let mut out = io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&small.to_rgb8()).ok()?;
    Some(out.into_inner())
}

/// (type, base64) for a request. `whole` sends the file exactly as it is, which enlarging needs.
pub fn for_request(path: &str, whole: bool) -> Option<(&'static str, String)> {
    let bytes = fs::read(path).ok()?;
    let (_, _, mime) = format_of(&bytes)?;
    if !whole && bytes.len() > REFERENCE_BYTES {
        return Some(("image/jpeg", BASE64_STANDARD.encode(as_jpeg(&decode(&bytes)?)?)));
    }
    Some((mime, BASE64_STANDARD.encode(bytes)))
}

/// Copies to `<folder>/<name>.<ext>`, or `<name> 2` and so on when another file has that name. Never overwrites. The name
/// appears only once the file is whole, and a copy that is there already, as after a crash, is not made again.
pub fn copy_new(source: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    write_new(&fs::read(source)?, source, folder, name, &source.extension().unwrap_or_default().to_string_lossy())
}

fn write_new(bytes: &[u8], source: &Path, folder: &Path, name: &str, ext: &str) -> io::Result<PathBuf> {
    // Two copies of one picture at once would write to the same unfinished file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(folder)?;
    // After a crash this can be another name for a finished copy. Writing into it would change that copy.
    let part = folder.join(format!(".{}.part", source.file_stem().unwrap_or_default().to_string_lossy()));
    if let Err(e) = fs::remove_file(&part) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    let mut free = None;
    for n in 1.. {
        let path = folder.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} {n}.{ext}") });
        match fs::metadata(&path) {
            Ok(about) if about.len() == bytes.len() as u64 && fs::read(&path).is_ok_and(|there| there == bytes) => return Ok(path),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                free = Some(n);
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let copied = File::create(&part).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    let named = copied.and_then(|()| {
        for n in free.unwrap_or(1).. {
            let path = folder.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} {n}.{ext}") });
            match fs::hard_link(&part, &path) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                // Some disks have no links. There the name is taken first and the file moved onto it.
                Err(_) => match OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(_) => return fs::rename(&part, &path).map(|()| path.clone()).inspect_err(|_| drop(fs::remove_file(&path))),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                },
            }
        }
        unreachable!()
    });
    let _ = fs::remove_file(&part);
    named
}

/// The type a person wants the file to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileType {
    AsMade,
    Png,
    Jpeg,
}

/// Saves a picture for a person under a name they can read, in the type they want and at its full size. Never overwrites.
pub fn save_for_person(source: &Path, folder: &Path, name: &str, kind: FileType) -> Result<PathBuf> {
    let failed = |_| err("disk", format!("The picture could not be saved in {}. Check that there is free space and that Nana Studio may use that folder.", folder.display()));
    let unreadable = || err("bad_picture", "This picture could not be opened.");
    match kind {
        FileType::AsMade => copy_new(source, folder, name).map_err(failed),
        FileType::Png => write_new(&as_png(&source.to_string_lossy()).ok_or_else(unreadable)?, source, folder, name, "png").map_err(failed),
        FileType::Jpeg => {
            let bytes = fs::read(source).map_err(|_| unreadable())?;
            if format_of(&bytes).is_some_and(|f| f.0 == ImageFormat::Jpeg) {
                return write_new(&bytes, source, folder, name, "jpg").map_err(failed);
            }
            let mut out = io::Cursor::new(Vec::new());
            let picture = decode(&bytes).ok_or_else(unreadable)?.to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&picture).map_err(|_| unreadable())?;
            write_new(out.get_ref(), source, folder, name, "jpg").map_err(failed)
        }
    }
}

/// The small picture that follows the pointer while one is dragged out of the window.
pub fn drag_picture(path: &Path) -> Option<Vec<u8>> {
    let mut out = io::Cursor::new(Vec::new());
    decode(&fs::read(path).ok()?)?.thumbnail(160, 160).write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The picture as PNG, for the clipboard.
pub fn as_png(path: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
    if format_of(&bytes)?.0 == ImageFormat::Png {
        return Some(bytes);
    }
    let mut out = io::Cursor::new(Vec::new());
    decode(&bytes)?.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(w, h).write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_saved_picture_is_whole_and_can_be_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Pictures").to_string_lossy().into_owned();
        let thumbs = dir.path().join("thumbs");
        let saved = save_picture(&folder, &thumbs, "a1", &png(1600, 900)).unwrap();
        assert_eq!((saved.width, saved.height), (1600, 900));
        assert!(saved.path.ends_with("Originals/a1.png"));
        let small = image::open(saved.thumb.unwrap()).unwrap();
        assert_eq!(small.width(), 720);
        assert_eq!(find_saved(&folder, &thumbs, "a1").unwrap().path, saved.path);
        assert!(find_saved(&folder, &thumbs, "a2").is_none());
        assert!(!fs::read_dir(dir.path().join("Pictures/Originals")).unwrap().any(|f| f.unwrap().path().to_string_lossy().ends_with(".part")));
    }

    #[test]
    fn something_that_cannot_be_opened_is_kept_but_is_not_a_picture() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(save_picture(&dir.path().to_string_lossy(), dir.path(), "a", b"hello"), Err(SaveError::NotAPicture)));
        assert_eq!(fs::read(dir.path().join("Originals/a.bin")).unwrap(), b"hello");
        let whole = png(64, 64);
        assert!(matches!(save_picture(&dir.path().to_string_lossy(), dir.path(), "b", &whole[..whole.len() / 2]), Err(SaveError::NotAPicture)));
        assert!(dir.path().join("Originals/b.png").exists());
    }

    #[test]
    fn a_saved_file_has_the_type_a_person_picked_at_full_size() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, out) = (dir.path().join("id1.png"), dir.path().join("id2.jpg"), dir.path().join("Out"));
        fs::write(&a, png(3500, 8)).unwrap();
        fs::write(&b, as_jpeg(&decode(&png(8, 8)).unwrap()).unwrap()).unwrap();
        for (source, kind, name, format) in [
            (&a, FileType::AsMade, "one.png", ImageFormat::Png),
            (&a, FileType::Jpeg, "one.jpg", ImageFormat::Jpeg),
            (&b, FileType::AsMade, "two.jpg", ImageFormat::Jpeg),
            (&b, FileType::Jpeg, "two.jpg", ImageFormat::Jpeg),
            (&b, FileType::Png, "two.png", ImageFormat::Png),
        ] {
            let saved = save_for_person(source, &out, name.split('.').next().unwrap(), kind).unwrap();
            assert_eq!(saved, out.join(name));
            assert_eq!(format_of(&fs::read(&saved).unwrap()).unwrap().0, format);
        }
        assert_eq!(image::open(out.join("one.jpg")).unwrap().width(), 3500);
        fs::write(&a, png(9, 9)).unwrap();
        assert_eq!(save_for_person(&a, &out, "one", FileType::AsMade).unwrap(), out.join("one 2.png"), "another picture never replaces a file");
        fs::write(&a, b"hello").unwrap();
        assert_eq!(save_for_person(&a, &out, "bad", FileType::Jpeg).unwrap_err().code, "bad_picture");
        assert_eq!(save_for_person(&b, &b, "x", FileType::AsMade).unwrap_err().code, "disk");
    }

    #[test]
    fn the_same_picture_saved_twice_at_once_is_one_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let (source, out) = (dir.path().join("s.png"), dir.path().join("Out"));
        fs::write(&source, vec![7; 20_000_000]).unwrap();
        let saved: Vec<_> = std::thread::scope(|s| (0..4).map(|_| s.spawn(|| copy_new(&source, &out, "Fly"))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap().unwrap()).collect());
        assert!(saved.iter().all(|p| *p == out.join("Fly.png")));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }

    #[test]
    fn a_copy_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.png");
        fs::write(&source, png(4, 4)).unwrap();
        let out = dir.path().join("Out");
        let first = copy_new(&source, &out, "01 Fly").unwrap();
        fs::write(&first, b"mine").unwrap();
        let second = copy_new(&source, &out, "01 Fly").unwrap();
        assert!(second.ends_with("01 Fly 2.png"));
        assert_eq!(fs::read(first).unwrap(), b"mine");
        assert_eq!(copy_new(&source, &out, "01 Fly").unwrap(), second, "the same picture is not exported twice");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 2, "nothing else is left behind");

        // A crash left the working name on the finished file, which was then edited in place.
        fs::hard_link(&second, out.join(".s.part")).unwrap();
        fs::write(&second, b"edited").unwrap();
        assert!(copy_new(&source, &out, "01 Fly").unwrap().ends_with("01 Fly 3.png"));
        assert_eq!(fs::read(second).unwrap(), b"edited");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    }

    #[test]
    fn a_heic_photo_is_kept_as_a_jpeg_the_right_way_up() {
        // Both are 300 x 200 with the left third red in Display P3 (204, 77, 77), and a tag that says how to turn them.
        let right: &[u8] = include_bytes!("../../tests/pictures/turned-right.heic");
        let left: &[u8] = include_bytes!("../../tests/pictures/turned-left.heic");
        let dir = tempfile::tempdir().unwrap();
        for (bytes, red, blue) in [(right, 20, 280), (left, 280, 20)] {
            let source = dir.path().join("-a photo.HEIC");
            fs::write(&source, bytes).unwrap();
            let kept = add_reference(dir.path(), &source, "photo").unwrap();
            assert!(kept.path.ends_with(".jpg"));
            assert_eq!(for_request(&kept.path, true).unwrap().0, "image/jpeg");
            let stored = fs::read(&kept.path).unwrap();
            assert!(!stored.windows(4).any(|w| w == b"Exif"));
            let picture = decode(&stored).unwrap().to_rgb8();
            assert_eq!(picture.dimensions(), (200, 300));
            let [r, g, b] = picture.get_pixel(100, red).0;
            assert!(r > 212 && g < 90 && b < 90, "the red is {r} {g} {b}");
            assert!(picture.get_pixel(100, blue).0[2] > 200);
            assert_eq!(image::open(&kept.thumb).unwrap().height(), 300);
            assert_eq!(fs::read(&source).unwrap(), bytes);
        }
        let cut = dir.path().join("cut.heic");
        fs::write(&cut, &right[..200]).unwrap();
        assert_eq!(add_reference(dir.path(), &cut, "cut").unwrap_err().code, "bad_reference");
        assert_eq!(fs::read_dir(dir.path().join("references")).unwrap().count(), 4, "nothing unfinished is left");
    }

    #[test]
    fn every_4k_shape_opens_and_a_bomb_does_not() {
        let longest = super::super::catalog::models().iter().flat_map(|m| m.shapes.clone()).map(|s| s.split(':').map(|n| n.parse::<u32>().unwrap()).max().unwrap()).max().unwrap();
        assert_eq!(longest, 21, "a new longer shape needs a look at the sizes below");
        let dir = tempfile::tempdir().unwrap();
        // Google's sizes for 4K at 8:1, 1:8, 21:9 and 1:1.
        for (n, (w, h)) in [(12_288, 1_536), (1_536, 12_288), (6_336, 2_688), (4_096, 4_096)].into_iter().enumerate() {
            let saved = save_picture(&dir.path().to_string_lossy(), &dir.path().join("thumbs"), &n.to_string(), &png(w, h)).unwrap();
            assert_eq!((saved.width, saved.height), (w, h));
        }
        // Small on disk, a gigabyte unpacked.
        let bomb = dir.path().join("bomb.png");
        fs::write(&bomb, png(16_000, 16_000)).unwrap();
        assert_eq!(add_reference(dir.path(), &bomb, "bomb").unwrap_err().code, "bad_reference");
        let huge = dir.path().join("huge.png");
        File::create(&huge).unwrap().set_len(MOST_FILE + 1).unwrap();
        let e = add_reference(dir.path(), &huge, "huge").unwrap_err();
        assert_eq!(e.message, "\"huge\" is larger than 100 MB. Use a smaller picture.");
        assert!(add_reference(dir.path(), dir.path(), "folder").is_err());
    }
}
