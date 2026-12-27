//! The paths that clients send. A client and the app can run in different folders, so a relative
//! path is resolved from the client's folder, which comes with each request.

use std::path::{Path, PathBuf};

use crate::{
    CameraParams, Command, MeasureParams, RenderParams, ScreenshotParams, StatusParams, ViewParams,
};

/// The parameters of a method, which can hold paths.
pub trait Paths {
    /// Every path in these. Implementations name every field, so that a new one does not compile
    /// until it is decided whether it is a path.
    fn paths(&mut self) -> Vec<&mut PathBuf>;

    /// Makes every path absolute. Relative ones start at `folder`. If it is not known, the first
    /// relative path is the error, as there is no telling which file was meant.
    fn start_at(&mut self, folder: Option<&Path>) -> Result<(), PathBuf> {
        for path in self.paths() {
            if path.is_absolute() {
                continue;
            }
            match folder {
                Some(folder) => *path = folder.join(&*path),
                None => return Err(path.clone()),
            }
        }
        Ok(())
    }
}

impl Paths for Command {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::Open {
                path,
                discard_unsaved: _,
            }
            | Self::Import {
                path,
                discard_unsaved: _,
            } => vec![path],
            Self::Save { path } => path.iter_mut().collect(),
            Self::ExportMesh {
                dir,
                name: _,
                format: _,
            }
            | Self::ExportSlices {
                dir,
                kind: _,
                name: _,
                unzipped: _,
            } => dir.iter_mut().collect(),
            Self::New {
                size: _,
                discard_unsaved: _,
            }
            | Self::SetBoxSize { size: _ }
            | Self::AddStep {
                name: _,
                script: _,
                built_in: _,
                ready_made: _,
            }
            | Self::RemoveStep { step: _ }
            | Self::MoveStep { step: _, to: _ }
            | Self::SetEnabled {
                step: _,
                enabled: _,
            }
            | Self::RenameStep { step: _, name: _ }
            | Self::SetScript { step: _, script: _ }
            | Self::SetValue { values: _ }
            | Self::Preview { step: _ }
            | Self::Undo
            | Self::Redo => Vec::new(),
        }
    }
}

impl Paths for ScreenshotParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self { path } = self;
        path.iter_mut().collect()
    }
}

impl Paths for RenderParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self {
            path,
            subject: _,
            region: _,
            yaw: _,
            pitch: _,
            lighting: _,
            width: _,
            height: _,
        } = self;
        path.iter_mut().collect()
    }
}

impl Paths for StatusParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self { scripts: _ } = self;
        Vec::new()
    }
}

impl Paths for MeasureParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self {
            step: _,
            extents: _,
            rays: _,
            points: _,
            volume: _,
            shape: _,
        } = self;
        Vec::new()
    }
}

impl Paths for ViewParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self {
            mode: _,
            section: _,
            thin_wall: _,
        } = self;
        Vec::new()
    }
}

impl Paths for CameraParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self {
            target: _,
            distance: _,
            yaw: _,
            pitch: _,
        } = self;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_starts_at_the_clients_folder() {
        let folder = std::env::temp_dir();
        let open = |path: PathBuf| Command::Open {
            path,
            discard_unsaved: false,
        };
        let mut relative = open("cow.distill".into());
        assert_eq!(relative.start_at(None), Err("cow.distill".into()));
        relative.start_at(Some(&folder)).unwrap();
        assert_eq!(relative, open(folder.join("cow.distill")));
        // An absolute one stays, and needs no folder.
        let before = relative.clone();
        relative.start_at(None).unwrap();
        relative.start_at(Some(&folder.join("other"))).unwrap();
        assert_eq!(relative, before);

        let mut render = RenderParams {
            path: Some("cow.png".into()),
            ..Default::default()
        };
        render.start_at(Some(&folder)).unwrap();
        assert_eq!(render.path, Some(folder.join("cow.png")));
    }
}
