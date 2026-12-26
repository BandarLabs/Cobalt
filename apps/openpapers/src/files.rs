//! Where the archive keeps a paper's text and pictures.
//!
//! The open papers are in a public store that answers with a plain list of
//! the files whose names start with something. A paper has a folder for each
//! of its versions, named "PMC4758960.1", holding its text in the journals'
//! markup and its figures.

use crate::reference::address;
use crate::tree::Source;

const STORE: &str = "https://pmc-oa-opendata.s3.amazonaws.com";
const SERVICE: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest";

/// The name of the service, for a sentence saying it did not answer.
pub const STORE_NAME: &str = "PMC Open Access";

/// Where a paper's text is, and the files beside it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Folder {
    pub text: String,
    /// The address its pictures are found beside.
    pub origin: String,
    pub files: Vec<String>,
}

/// The address of the list of a paper's files. The dot keeps PMC12 from
/// answering with the files of PMC123.
pub fn list_of(number: u32) -> String {
    format!("{STORE}/?list-type=2&prefix=PMC{number}.")
}

/// The other place a text can be had, without its pictures. It is slower.
pub fn without_pictures(number: u32) -> Folder {
    Folder {
        text: format!("{SERVICE}/PMC{number}/fullTextXML"),
        origin: address(number),
        files: Vec::new(),
    }
}

/// Reads the list, and gives the newest version that has a text.
pub fn read(number: u32, bytes: &[u8]) -> Option<Folder> {
    let source = Source::new(std::str::from_utf8(bytes).ok()?);
    let tree = source.tree();
    let start = format!("PMC{number}.");
    let mut found: Vec<(u32, String)> = Vec::new();
    for file in tree
        .all()
        .into_iter()
        .filter(|part| part.name == "Contents")
    {
        let key = file
            .child("Key")
            .map(super::tree::Element::words)
            .unwrap_or_default();
        let Some((folder, name)) = key.split_once('/') else {
            continue;
        };
        let version = folder
            .strip_prefix(&start)
            .and_then(|version| version.parse().ok());
        if let Some(version) = version {
            found.push((version, name.to_owned()));
        }
    }
    // Other files can end the same way. The text has the folder's own name.
    let text = |version: u32| format!("{start}{version}.xml");
    let version = found
        .iter()
        .filter(|(version, name)| *name == text(*version))
        .map(|(version, _)| *version)
        .max()?;
    let origin = format!("{STORE}/{start}{version}/");
    Some(Folder {
        text: format!("{origin}{}", text(version)),
        origin,
        files: found
            .into_iter()
            .filter(|(known, name)| *known == version && is_plain(name))
            .map(|(_, name)| name)
            .collect(),
    })
}

/// A name that can only be a file in the folder it was listed in.
fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(keys: &[&str]) -> Vec<u8> {
        let mut out = String::from("<?xml version=\"1.0\"?>\n<ListBucketResult><Name>x</Name>");
        for key in keys {
            out.push_str(&format!(
                "<Contents><Key>{key}</Key><Size>1</Size></Contents>"
            ));
        }
        out.push_str("</ListBucketResult>");
        out.into_bytes()
    }

    #[test]
    fn the_newest_version_with_a_text_is_chosen_with_its_own_files() {
        let bytes = list(&[
            "PMC12.1/PMC12.1.xml",
            "PMC12.1/old.jpg",
            "PMC12.10/PMC12.10.xml",
            "PMC12.10/new.jpg",
            "PMC12.10/new-treatment1.xml",
            "PMC12.11/PMC12.11.pdf",
        ]);
        let folder = read(12, &bytes).unwrap();
        assert_eq!(folder.text, format!("{STORE}/PMC12.10/PMC12.10.xml"));
        assert_eq!(folder.origin, format!("{STORE}/PMC12.10/"));
        assert!(folder.files.contains(&"new.jpg".to_owned()));
        assert!(!folder.files.contains(&"old.jpg".to_owned()));
    }

    #[test]
    fn a_file_that_is_not_in_the_folder_is_not_believed() {
        let bytes = list(&[
            "PMC12.1/PMC12.1.xml",
            "PMC12.1/../secret.jpg",
            "PMC12.1/a b.jpg",
            "PMC99.1/c.jpg",
        ]);
        assert_eq!(read(12, &bytes).unwrap().files, ["PMC12.1.xml"]);
    }

    #[test]
    fn a_paper_the_store_does_not_have_gives_nothing() {
        assert_eq!(read(12, &list(&[])), None);
        assert_eq!(read(12, b"<html>Sorry</html>"), None);
        assert_eq!(read(12, b"\xff\xfe"), None);
    }
}
