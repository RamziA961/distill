//! Combines several files into one.

use std::{
    io::{self, Cursor, Write},
    sync::Mutex,
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// Files that are written as a single file. This is a zip, or the file itself if there is only
/// one.
#[derive(Default)]
pub struct Pack(Mutex<Vec<(String, Vec<u8>)>>);

impl Pack {
    /// Adds the file `name`, with the content that `write` produces. Several files can be added
    /// at the same time.
    pub fn write(
        &self,
        name: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut contents = Vec::new();
        write(&mut contents)?;
        let mut files = self.0.lock().expect("no writer panics");
        files.push((name.to_string(), contents));
        Ok(())
    }

    /// The content to write, where a zip has its files sorted by name.
    pub fn finish(self) -> io::Result<Vec<u8>> {
        let mut files = self.0.into_inner().expect("no writer panics");
        if files.len() == 1 {
            return Ok(files.remove(0).1);
        }
        files.sort();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        // Images are already compressed.
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, contents) in files {
            zip.start_file(name, options)?;
            zip.write_all(&contents)?;
        }
        Ok(zip.finish()?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn pack(files: &[(&str, &str)]) -> Vec<u8> {
        let pack = Pack::default();
        for (name, contents) in files {
            pack.write(name, |out| out.write_all(contents.as_bytes()))
                .unwrap();
        }
        pack.finish().unwrap()
    }

    #[test]
    fn one_file_is_itself_and_several_are_a_zip_in_order() {
        assert_eq!(pack(&[("a", "alone")]), b"alone");

        let packed = pack(&[("b", "second"), ("a", "first")]);
        let mut zip = zip::ZipArchive::new(Cursor::new(packed)).unwrap();
        let mut contents = Vec::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            contents.push((file.name().unwrap().to_string(), text));
        }
        let expected = [("a", "first"), ("b", "second")];
        assert_eq!(contents, expected.map(|(n, t)| (n.into(), t.into())));
    }
}
