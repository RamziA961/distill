//! What the app is asked to do from the command line: open its window, perhaps on a file,
//! or carry out a command on an object without a window, such as exporting its result.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use distill_protocol::{MeasureParams, SliceKind};

/// Turns a mesh into a signed distance field, runs shader steps over it, and exports the
/// result as a mesh or PNG slices. With no command, opens the window; a command runs the
/// object's pipeline without one.
#[derive(Parser, Debug, PartialEq)]
#[command(name = "distill", args_conflicts_with_subcommands = true)]
pub struct Launch {
    /// A .distill.ron object or an OBJ mesh to open in the window.
    pub file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<LaunchCommand>,
}

/// A command carried out without a window. Each opens the object, waits for its pipeline
/// to run, and exits with 1, saying why on stderr, if a step that is on does not compile or
/// run.
#[derive(Subcommand, Debug, PartialEq)]
pub enum LaunchCommand {
    /// Writes the result: the mesh as OBJ and STL, and PNG slices if asked for. Prints each
    /// mesh file written and the slices' folder, one a line; writes nothing if anything
    /// fails.
    Export(ExportArgs),
    /// Measures the result, as the control server's `distill/measure` does, and prints its
    /// answer as one line of JSON.
    Measure(MeasureArgs),
}

impl LaunchCommand {
    /// The object the command is carried out on.
    pub fn object(&self) -> &ObjectArgs {
        match self {
            Self::Export(args) => &args.object,
            Self::Measure(args) => &args.object,
        }
    }
}

/// What every command takes: the object, and how long its pipeline may take.
#[derive(clap::Args, Debug, PartialEq)]
pub struct ObjectArgs {
    /// The .distill.ron object, or an OBJ mesh as an object with no steps.
    pub file: PathBuf,
    /// How many seconds the pipeline may take to run before the command gives up.
    #[arg(long, value_name = "SECONDS", default_value_t = 300)]
    pub timeout: u64,
}

/// Writing the result.
#[derive(clap::Args, Debug, PartialEq)]
pub struct ExportArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// The folder to write into, made if missing.
    pub dir: PathBuf,
    /// What to name the files written, without an extension. By default the object's file
    /// name without its extension, such as `cow`.
    #[arg(long)]
    pub name: Option<String>,
    /// Writes a PNG for each layer of the grid too, showing this.
    #[arg(long, value_name = "KIND")]
    pub slices: Option<Slices>,
}

/// Measuring the result.
#[derive(clap::Args, Debug, PartialEq)]
pub struct MeasureArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// What to measure, as JSON in the form `distill/measure` takes: extents, rays, points
    /// and the volume, such as `{"volume": true}`.
    #[arg(value_name = "JSON", value_parser = measure_params)]
    pub request: MeasureParams,
}

fn measure_params(json: &str) -> Result<MeasureParams, String> {
    serde_json::from_str(json).map_err(|error| error.to_string())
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
    fn export_takes_a_file_a_folder_and_perhaps_a_name_slices_and_a_timeout() {
        assert_eq!(
            read("export --slices signed_distance cow.obj out --timeout 60")
                .unwrap()
                .command,
            Some(LaunchCommand::Export(ExportArgs {
                object: ObjectArgs {
                    file: "cow.obj".into(),
                    timeout: 60,
                },
                dir: "out".into(),
                name: None,
                slices: Some(Slices::SignedDistance),
            }))
        );
        let export = read("export cow.obj out --name bust")
            .unwrap()
            .command
            .unwrap();
        assert_eq!(export.object().timeout, 300);
        let LaunchCommand::Export(args) = export else {
            panic!("not an export: {export:?}");
        };
        assert_eq!(args.name.as_deref(), Some("bust"));
    }

    #[test]
    fn measure_takes_a_file_and_a_request_as_the_control_server_reads_it() {
        let line = [
            "distill",
            "measure",
            "cow.obj",
            r#"{"volume": true, "points": [[0, 1, 2]]}"#,
        ];
        let Some(LaunchCommand::Measure(args)) = Launch::try_parse_from(line).unwrap().command
        else {
            panic!("not a measurement");
        };
        assert_eq!(args.object.file, PathBuf::from("cow.obj"));
        assert_eq!(
            args.request,
            MeasureParams {
                volume: true,
                points: vec![[0.0, 1.0, 2.0]],
                ..MeasureParams::default()
            }
        );
        for request in ["", "volume", r#"{"volume": "yes"}"#, r#"{"volumes": true}"#] {
            let line = ["distill", "measure", "cow.obj", request];
            assert!(Launch::try_parse_from(line).is_err(), "{request}");
        }
        assert!(read("measure cow.obj").is_err());
    }

    #[test]
    fn a_command_missing_or_misnaming_something_is_refused() {
        for line in [
            "export",
            "export cow.obj",
            "export cow.obj out --slices sideways",
            "export cow.obj out --wait",
            "export cow.obj out --timeout soon",
            "export cow.obj bunny.obj out",
            "run cow.obj --export out",
            "cow.obj export out",
        ] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn every_kind_of_slice_has_its_control_server_name() {
        for slices in Slices::value_variants() {
            let name = slices.to_possible_value().unwrap().get_name().to_string();
            let kind = SliceKind::from(*slices);
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(name, json);
        }
        assert_eq!(Slices::value_variants().len(), SliceKind::ALL.len());
    }
}
