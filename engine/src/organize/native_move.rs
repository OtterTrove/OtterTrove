//! A same-volume move can rename a file without reading video data.
use crate::model::Operation;
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct Identity {
    volume: u64,
    file: [u8; 16],
}

pub(super) fn candidate(op: &Operation) -> Option<Identity> {
    platform::candidate(Path::new(op.source.as_deref()?), Path::new(&op.target))
}

impl Identity {
    pub(crate) fn verify(self, op: &Operation, path: &Path) -> anyhow::Result<()> {
        self.checked(op, path, false).map(drop)
    }

    fn checked(self, op: &Operation, path: &Path, for_mutation: bool) -> anyhow::Result<File> {
        let file = platform::open(path, for_mutation)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && !super::is_reparse(&meta) && platform::identity(&file)? == self,
            "文件身份与移动日志不一致：{}",
            path.display()
        );
        ensure!(
            meta.len() == op.size
                && super::modified_time(&meta)?
                    == op.modified.as_deref().context("缺少源文件快照")?,
            "文件已变化：{}",
            path.display()
        );
        Ok(file)
    }

    pub(super) fn move_path(
        self,
        op: &Operation,
        source: &Path,
        target: &Path,
    ) -> anyhow::Result<()> {
        let file = self.checked(op, source, true)?;
        platform::rename(&file, target)?;
        drop(file);
        self.verify(op, target)
    }

    /// Remove a legacy source path after a previous hard-link publication.
    /// New moves never create that state, but older interrupted plans can.
    pub(super) fn remove_source(
        self,
        op: &Operation,
        source: &Path,
        target: &Path,
    ) -> anyhow::Result<()> {
        let source_file = self.checked(op, source, true)?;
        self.verify(op, target)?;
        drop(source_file);
        std::fs::remove_file(source)?;
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::OpenOptions,
        io,
        mem::{offset_of, size_of},
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::*;

    pub(super) fn open(path: &Path, for_mutation: bool) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | if for_mutation { DELETE } else { 0 })
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
    }

    pub(super) fn identity(file: &File) -> anyhow::Result<Identity> {
        let mut info = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                (&mut info as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let id = info.FileId.Identifier;
        ensure!(
            info.VolumeSerialNumber != 0 && id != [0; 16],
            "无法确认卷和文件标识"
        );
        Ok(Identity {
            volume: info.VolumeSerialNumber,
            file: id,
        })
    }

    pub(super) fn candidate(source: &Path, target: &Path) -> Option<Identity> {
        let file = open(source, false).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || super::super::is_reparse(&meta) {
            return None;
        }
        let id = identity(&file).ok()?;
        for path in target.parent()?.ancestors() {
            match open(path, false) {
                Ok(dir) => {
                    let meta = dir.metadata().ok()?;
                    return (meta.is_dir()
                        && !super::super::is_reparse(&meta)
                        && identity(&dir).ok()?.volume == id.volume)
                        .then_some(id);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            }
        }
        None
    }

    pub(super) fn rename(file: &File, target: &Path) -> anyhow::Result<()> {
        let name: Vec<u16> = target.as_os_str().encode_wide().collect();
        let name_bytes = u32::try_from(name.len() * size_of::<u16>())?;
        let name_offset = offset_of!(FILE_RENAME_INFO, FileName);
        let bytes = (name_offset + name_bytes as usize + size_of::<u16>())
            .max(size_of::<FILE_RENAME_INFO>());
        // A pointer-sized buffer supplies the alignment of FILE_RENAME_INFO.
        let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        let result = unsafe {
            // Zero initialization sets ReplaceIfExists to false and RootDirectory to NULL.
            (*info).FileNameLength = name_bytes;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                name.len(),
            );
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                u32::try_from(bytes)?,
            )
        };
        if result == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn candidate(_: &Path, _: &Path) -> Option<Identity> {
        None
    }
    pub(super) fn open(_: &Path, _: bool) -> anyhow::Result<File> {
        unsupported()
    }
    pub(super) fn identity(_: &File) -> anyhow::Result<Identity> {
        unsupported()
    }
    pub(super) fn rename(_: &File, _: &Path) -> anyhow::Result<()> {
        unsupported()
    }
    fn unsupported<T>() -> anyhow::Result<T> {
        anyhow::bail!("此移动日志需要在原 Windows 卷核对")
    }
}
