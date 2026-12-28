//! PowerPoint files.
use crate::package::Package;
use crate::text::Writer;
use crate::{Error, Result};

pub fn write(_: &Package, _: &mut Writer) -> Result<()> {
    Err(Error("PowerPoint files are not supported yet".into()))
}
