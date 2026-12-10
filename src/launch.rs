//! What the app is asked to do from the command line: open its window, perhaps on a file,
//! or run an object's pipeline without a window and export the result.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use distill_protocol::SliceKind;

/// Turns a mesh into a signed distance field, runs shader steps over it, and exports the
/// result as a mesh or PNG slices. With no command, opens the window.
#[derive(Parser, Debug, PartialEq)]
#[command(name = "distill", args_conflicts_with_subcommands = true)]
pub struct Launch {
    /// A .distill.ron object or an OBJ mesh to open in the window.
    pub file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<LaunchCommand>,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum LaunchCommand {
    /// Runs an object's pipeline without a window and writes the result: the mesh as OBJ
    /// and STL, and PNG slices if asked for. Prints each mesh file written and the slices'
    /// folder, one a line. Exits with 1, writing nothing, if a step does not compile or
    /// run.
    Run(RunArgs),
}

/// A run without a window.
#[derive(clap::Args, Debug, PartialEq)]
pub struct RunArgs {
    /// The .distill.ron object to run, or an OBJ mesh to run with no steps.
    pub file: PathBuf,
    /// The folder to write into, made if missing.
    #[arg(long, value_name = "DIR")]
    pub export: PathBuf,
    /// What to name the files written, without an extension. By default the object's file
    /// name without its extension, such as `cow`.
    #[arg(long)]
    pub name: Option<String>,
    /// Writes a PNG for each layer of the grid too, showing this.
    #[arg(long, value_name = "KIND")]
    pub slices: Option<Slices>,
}

/// What slices show, named as the control server names them.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
#[value(rename_all = "snake_case")]
pub enum Slices {
    /// White outside the surface, black inside.
    Occupancy,
    /// Blue inside, red outside, green near the surface.
    SignedDistance,
    /// The distance to the surface, from black near it to white far away.
    AbsoluteDistance,
    /// One image looking down the grid, brightest where the surface is.
    MaximumSurfaceProjection,
}

impl From<Slices> for SliceKind {
    fn from(slices: Slices) -> Self {
        match slices {
            Slices::Occupancy => SliceKind::Occupancy,
            Slices::SignedDistance => SliceKind::SignedDistance,
            Slices::AbsoluteDistance => SliceKind::AbsoluteDistance,
            Slices::MaximumSurfaceProjection => SliceKind::MaximumSurfaceProjection,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn read(line: &str) -> Result<Launch, clap::Error> {
        Launch::try_parse_from(std::iter::once("distill").chain(line.split_whitespace()))
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Launch::command().debug_assert();
    }

    #[test]
    fn no_arguments_or_a_file_open_the_window() {
        assert_eq!(
            read("").unwrap(),
            Launch {
                file: None,
                command: None
            }
        );
        assert_eq!(
            read("cow.distill.ron").unwrap().file,
            Some("cow.distill.ron".into())
        );
        assert!(read("a.obj b.obj").is_err());
    }

    #[test]
    fn run_takes_a_file_a_folder_and_perhaps_slices() {
        assert_eq!(
            read("run --slices signed_distance --export out cow.obj")
                .unwrap()
                .command,
            Some(LaunchCommand::Run(RunArgs {
                file: "cow.obj".into(),
                export: "out".into(),
                name: None,
                slices: Some(Slices::SignedDistance),
            }))
        );
    }

    #[test]
    fn a_run_missing_or_misnaming_something_is_refused() {
        for line in [
            "run",
            "run cow.obj",
            "run --export out",
            "run cow.obj --export out --slices sideways",
            "run cow.obj --export out --wait",
            "run cow.obj bunny.obj --export out",
        ] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn every_kind_of_slice_has_its_control_server_name() {
        for slices in Slices::value_variants() {
            let name = slices.to_possible_value().unwrap().get_name().to_string();
            let kind = SliceKind::from(*slices);
            let json = format!("{kind:?}")
                .chars()
                .enumerate()
                .flat_map(|(index, c)| {
                    let lower = c.to_ascii_lowercase();
                    if c.is_uppercase() && index > 0 {
                        vec!['_', lower]
                    } else {
                        vec![lower]
                    }
                })
                .collect::<String>();
            assert_eq!(name, json);
        }
        assert_eq!(Slices::value_variants().len(), SliceKind::ALL.len());
    }
}
