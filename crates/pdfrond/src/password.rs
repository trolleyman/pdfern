//! Giving a document a password, changing it, and taking it off. It takes effect when the document is saved.
use crate::crypt::{Crypt, Secret};
use crate::document::Lock;
use crate::{Document, Error};

impl Document {
    /// Whether the document needs a password to be opened, once it is saved. Some files are locked and yet open without one.
    pub fn has_password(&self) -> bool {
        match self.file.lock {
            Lock::AsBefore => self.file.crypt.is_some() && {
                let ids = self.file.trailer.raw("ID").array().and_then(|a| a.first()).cloned().unwrap_or_default();
                Crypt::new(&self.file.locks, ids.str().unwrap_or_default(), &Secret::Password("".into())).is_err()
            },
            Lock::Open => false,
            Lock::New(_) => true,
        }
    }

    /// Whether saving gives the file another password than it has now, or takes it off. That breaks signatures.
    pub fn changes_password(&self) -> bool {
        !matches!(self.file.lock, Lock::AsBefore)
    }

    /// Whether another version is locked in the same way.
    pub fn same_password(&self, other: &Document) -> bool {
        match (&self.file.lock, &other.file.lock) {
            (Lock::AsBefore, Lock::AsBefore) | (Lock::Open, Lock::Open) => true,
            (Lock::New(a), Lock::New(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// A version that is locked with a new password when it is saved.
    pub fn with_password(&self, password: &str) -> Result<Document, Error> {
        let lock = Crypt::lock(password).map_err(|e| Error(e.into()))?;
        let mut new = self.with([]);
        new.file.lock = Lock::New(lock.into());
        new.file.secret = Secret::Password(password.into());
        Ok(new)
    }

    /// A version that anyone can open once it is saved.
    pub fn without_password(&self) -> Document {
        let mut new = self.with([]);
        new.file.lock = if self.file.crypt.is_some() { Lock::Open } else { Lock::AsBefore };
        new.file.secret = Secret::Password("".into());
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXTS: [&str; 5] = ["(Hidden words) Tj", "Hidden title", "Older title", "Hidden note", "Hidden data"];

    /// A page with a font, a title that was changed since, a comment, and a stream that says it is not encrypted.
    fn letter() -> Document {
        let content = "BT /F 12 Tf 10 50 Td (Hidden words) Tj ET";
        let text = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R/Data 8 0 R>> endobj\n2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>/Annots[7 0 R]>> endobj\n\
             4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n6 0 obj <</Title(Older title)>> endobj\n\
             7 0 obj <</Type/Annot/Subtype/Text/Rect[1 1 9 9]/Contents(Hidden note)>> endobj\n\
             8 0 obj <</Length 11/Filter/Crypt>> stream\nHidden data\nendstream endobj\ntrailer <</Root 1 0 R/Info 6 0 R>>\n",
            content.len()
        );
        Document::open(text.into_bytes()).unwrap().with_title("Hidden title").unwrap()
    }

    fn has(data: &[u8], text: &str) -> bool {
        data.windows(text.len()).any(|w| w == text.as_bytes())
    }

    fn needs_password(data: &[u8], password: &str) -> bool {
        Document::open_with_password(data.to_vec(), password).is_err_and(|e| e.needs_password())
    }

    #[test]
    fn giving_changing_and_taking_off() {
        let plain = letter();
        assert!(!plain.has_password() && !plain.changes_password());
        assert!(plain.with_password("").is_err() && !plain.without_password().changes_password());
        let locked = plain.with_password("Gr\u{FC}n").unwrap();
        assert!(locked.has_password() && locked.changes_password() && !locked.same_password(&plain) && locked.same_page(&plain, 0));
        let data = locked.save();
        assert!(TEXTS.iter().all(|t| !has(&data, t)), "nothing readable is left");
        assert!(needs_password(&data, "") && needs_password(&data, "gr\u{FC}n"));

        // Later changes go after it, and keep the password.
        let again = Document::open_with_password(data, "Gr\u{FC}n").unwrap();
        assert!(again.has_password() && !again.changes_password());
        assert_eq!(again.title().as_deref(), Some("Hidden title"));
        assert!(again.render(0, 2.0).unwrap().rgba == plain.render(0, 2.0).unwrap().rgba);
        let root = again.file.get(&again.file.trailer, "Root");
        assert_eq!(again.file.decode(again.file.get(root.dict().unwrap(), "Data").stream().unwrap()), b"Hidden data");
        let turned = again.rotate_page(0, 1).unwrap().save();
        assert!(turned.starts_with(&again.file.data) && needs_password(&turned, ""));

        // Another password, of which the old one opens nothing.
        let other = Document::open_with_password(turned, "Gr\u{FC}n").unwrap().with_password("other").unwrap();
        let data = other.save();
        assert!(needs_password(&data, "Gr\u{FC}n") && other.reopen(data.clone()).unwrap().page_turn(0) == 90);
        assert_eq!(data.windows(5).filter(|w| w == b"%%EOF").count(), 1);

        let open = other.reopen(data).unwrap().without_password();
        assert!(!open.has_password() && open.changes_password());
        let open = Document::open(open.save()).unwrap();
        assert!(!open.has_password() && open.file.trailer.raw("Encrypt").is_null());
        assert_eq!(open.title().as_deref(), Some("Hidden title"));
        // Programs that print get it without the password, also before it is saved.
        assert!(Document::open(locked.save_unlocked()).is_ok());
    }

    #[test]
    fn titles_in_the_trailer_are_hidden() {
        let text = "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n\
                    3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]>> endobj\ntrailer <</Root 1 0 R/Info <</Title(Hidden title)>>>>\n";
        let data = Document::open(text.into()).unwrap().with_password("a").unwrap().save();
        assert!(!has(&data, "Hidden title"));
        assert_eq!(Document::open_with_password(data, "a").unwrap().title().as_deref(), Some("Hidden title"));
    }
}
