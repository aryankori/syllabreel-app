//! Reads a syllabus file. Text is read as it is; a PDF goes through `pdftotext`
//! as an external program, because it keeps table columns in place.
//!
//! Two different programs carry that name. Poppler's `-layout` keeps table rows
//! aligned; Xpdf (the one inside Git for Windows) needs `-table` for that. So
//! every `pdftotext` on PATH is looked at, and Poppler's is used if there is one.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::{Error, Result};

pub fn read(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|source| Error::Read {
        path: path.display().to_string(),
        source,
    })?;
    if bytes.starts_with(b"%PDF") {
        return read_pdf(path);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Err(Error::Invalid(format!(
            "{} is a Word or zip file. Save it as PDF or text first",
            path.display()
        )));
    }
    Ok(String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .to_string())
}

fn read_pdf(path: &Path) -> Result<String> {
    let (program, mode) = find_pdftotext()?;
    let output = Command::new(&program)
        .args([mode, "-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .map_err(|e| Error::Program {
            program: "pdftotext".into(),
            message: e.to_string(),
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(Error::Program {
            program: "pdftotext".into(),
            message,
        });
    }
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    if text.trim().is_empty() {
        return Err(Error::Invalid(format!(
            "{} has no text layer (it looks like a scan). Run OCR on it first",
            path.display()
        )));
    }
    Ok(text)
}

/// The program to run and the option that keeps tables in shape.
fn find_pdftotext() -> Result<(PathBuf, &'static str)> {
    let name = format!("pdftotext{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut fallback = None;
    for program in std::env::split_paths(&path)
        .map(|dir| dir.join(&name))
        .filter(|p| p.is_file())
    {
        let Ok(output) = Command::new(&program).arg("-v").output() else {
            continue;
        };
        let version = [output.stdout, output.stderr].concat();
        if String::from_utf8_lossy(&version)
            .to_lowercase()
            .contains("poppler")
        {
            return Ok((program, "-layout"));
        }
        fallback.get_or_insert((program, "-table"));
    }
    fallback.ok_or_else(|| Error::MissingProgram {
        program: "pdftotext".into(),
        hint: "It comes with Poppler and with MiKTeX.".into(),
    })
}
