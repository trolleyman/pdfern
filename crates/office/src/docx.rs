//! Word files.
use crate::package::Package;
use crate::text::Writer;
use crate::{Error, Result};

pub fn write(_: &Package, _: &mut Writer) -> Result<()> {
    Err(Error("Word files are not supported yet".into()))
}
