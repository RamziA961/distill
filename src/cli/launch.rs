//! Reads the command line: what to open, and possibly a job to carry out on it, such as exporting
//! its result, with or without a window.

use std::path::PathBuf;

use clap::{ArgGroup, Parser, Subcommand};
use distill_core::WorkBox;
use distill_protocol::{MeasureParams, MeshFormat, Ray, Region, SliceKind};

use crate::output::OFFERS_SHARP_EDGES;

/// Runs shader steps on the signed distance field of a mesh, and exports the result.
///
/// The result is written as a mesh or as PNG slices. An object can also start empty, with steps
/// that add its shapes.
///
/// Without a command, the window opens with nothing in it. `new`, `open`, `export` and `measure`
/// open it too. With `--headless`, `export` and `measure` run without a window and exit once they
/// are done. `mcp` and `call` are for agents and scripts, which use the windows that are open.
#[derive(Parser, Debug, PartialEq)]
#[command(name = "distill", version)]
pub struct Launch {
    #[command(subcommand)]
    pub command: Option<LaunchCommand>,
}

/// What to do when the app starts. The descriptions here are what `distill --help` shows.
#[derive(Subcommand, Clone, Debug, PartialEq)]
pub enum LaunchCommand {
    /// Starts an object without a mesh, whose steps add its shapes.
    New {
        /// The side of the box to work in, in model units. It is best to choose about the size
        /// of the model.
        #[arg(
            long,
            value_parser = work_box,
            default_value_t = WorkBox::default().side(),
            allow_negative_numbers = true
        )]
        size: f32,
    },
    /// Opens a .distill object, or an OBJ, STL or glTF mesh as an object without steps.
    Open { file: PathBuf },
    /// Runs an MCP server on stdin and stdout, through which an agent can use the app.
    ///
    /// MCP clients start this themselves. It uses a window that is open, or opens one.
    #[cfg(not(target_family = "wasm"))]
    Mcp,
    /// Calls a method of an open window's control server, and prints the answer as JSON.
    #[cfg(not(target_family = "wasm"))]
    Call {
        /// The number of the window to call, if several are open. The error without it lists them.
        #[arg(long, value_name = "NUMBER")]
        window: Option<distill_local::connection::WindowId>,
        /// The method, such as `distill/status`.
        method: String,
        /// Its parameters, as JSON.
        #[arg(default_value = "{}")]
        params: String,
    },
    #[command(flatten)]
    Job(Job),
    /// Works on a mesh file, without a window or a GPU.
    #[command(subcommand)]
    Mesh(MeshCommand),
}

/// Something to do with a mesh file.
#[derive(Subcommand, Clone, Debug, PartialEq)]
pub enum MeshCommand {
    /// Finds what is wrong with a mesh, such as holes.
    ///
    /// Prints one line of JSON, which counts each kind of problem. The mesh can come from any
    /// program. The exit code is 1 only if the file cannot be read, and not if problems are found.
    Check {
        /// An OBJ, STL or glTF mesh.
        file: PathBuf,
    },
}

/// Something to do with an object once its pipeline has run. If a step that is switched on does
/// not compile or run, the job fails and says why on stderr.
#[derive(Subcommand, Clone, Debug, PartialEq)]
pub enum Job {
    /// Writes the result as a mesh, and also as PNG slices if asked for.
    ///
    /// Prints each file that was written on its own line, or the folder for unzipped slices. If
    /// anything fails, nothing is written.
    Export(ExportArgs),
    /// Measures the result.
    ///
    /// Prints the answer as one line of JSON, in the same form as the control server's
    /// `distill/measure`.
    Measure(MeasureArgs),
}

impl Job {
    /// The object that the job works on.
    pub fn object(&self) -> &ObjectArgs {
        match self {
            Self::Export(args) => &args.object,
            Self::Measure(args) => &args.object,
        }
    }
}

/// The options of every job: the object, whether to run without a window, and how long its
/// pipeline may take.
#[derive(clap::Args, Clone, Debug, PartialEq)]
pub struct ObjectArgs {
    /// The .distill object, or an OBJ, STL or glTF mesh as an object without steps.
    pub file: PathBuf,
    /// Runs without a window and exits once done. The exit code is 0, or 1 if anything failed.
    #[arg(long)]
    pub headless: bool,
    /// How many seconds the pipeline may take to run before the job gives up.
    #[arg(
        long,
        value_name = "SECONDS",
        default_value_t = 300,
        allow_negative_numbers = true
    )]
    pub timeout: u64,
}

/// The options for writing the result.
#[derive(clap::Args, Clone, Debug, PartialEq)]
pub struct ExportArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// The folder to write into. It is created if it does not exist.
    pub dir: PathBuf,
    /// The name of the written files, without an extension. The default is the file name of the
    /// object without its extension, such as `cow`.
    #[arg(long)]
    pub name: Option<String>,
    /// The format of the mesh.
    #[arg(long, value_name = "FORMAT", default_value = "stl")]
    pub format: MeshFormat,
    /// Makes the mesh from the scripts themselves instead of the voxels, which gives it sharp
    /// edges. Only objects that start without a mesh can be exported like this.
    #[arg(long, hide = !OFFERS_SHARP_EDGES)]
    pub sharp_edges: bool,
    /// Also writes a PNG for each layer of the grid, which shows this. All of them go into one
    /// zip.
    #[arg(long, value_name = "KIND")]
    pub slices: Option<SliceKind>,
    /// Writes each slice as a separate file, and not in a zip.
    #[arg(long, requires = "slices")]
    pub unzipped: bool,
}

/// The options for measuring the result. Each flag asks for one thing, and at least one is
/// needed. All of them except `--shape`, `--volume` and `--step` can be given several times. The
/// answers are in the same order as the flags.
#[derive(clap::Args, Clone, Debug, PartialEq)]
#[command(group = ArgGroup::new("asked")
    .args(["shape", "volume", "points", "rays", "extents"])
    .required(true)
    .multiple(true))]
pub struct MeasureArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// Measures the model after this step, counted from 0, instead of the final result.
    #[arg(long, allow_negative_numbers = true)]
    pub step: Option<usize>,
    /// Describes the solid as a whole: its pieces, what it rests on, and its size at several
    /// heights from bottom to top.
    #[arg(long)]
    pub shape: bool,
    /// The solid's volume, in cubic model units.
    #[arg(long)]
    pub volume: bool,
    /// The distance from a point to the surface, which is negative inside.
    #[arg(long = "point", value_name = "X,Y,Z", value_parser = vector, allow_hyphen_values = true)]
    pub points: Vec<[f32; 3]>,
    /// Every place where a ray crosses the surface, nearest first, with the surface's normal
    /// there. The direction does not need to have a length of 1.
    #[arg(
        long = "ray",
        num_args = 2,
        value_names = ["ORIGIN", "DIRECTION"],
        value_parser = vector,
        allow_hyphen_values = true
    )]
    pub rays: Vec<[f32; 3]>,
    /// The box around the part of the solid within a region. The region is `all`, or a range on
    /// each axis that should be limited. Either end can be left open, as in `y=0.12..`
    /// (everything above 0.12) or `x=-1..1,z=..0`.
    #[arg(long = "extent", value_name = "REGION", value_parser = region, allow_hyphen_values = true)]
    pub extents: Vec<Region>,
}

impl MeasureArgs {
    /// The request, in the form that the control server's `distill/measure` takes.
    pub fn request(&self) -> MeasureParams {
        MeasureParams {
            step: self.step,
            extents: self.extents.clone(),
            rays: self
                .rays
                .chunks(2)
                .map(|ray| Ray {
                    origin: ray[0],
                    direction: ray[1],
                })
                .collect(),
            points: self.points.clone(),
            volume: self.volume,
            shape: self.shape,
        }
    }
}

/// The side of a work box, if it is within the allowed range.
fn work_box(text: &str) -> Result<f32, String> {
    let size: f32 = text
        .parse()
        .map_err(|_| format!("{text:?} is not a number"))?;
    let work_box = WorkBox::new(size).map_err(|error| error.to_string())?;
    Ok(work_box.side())
}

/// Reads `x,y,z`.
fn vector(text: &str) -> Result<[f32; 3], String> {
    let numbers: Vec<&str> = text.split(',').collect();
    let [x, y, z] = numbers[..] else {
        return Err(format!("{text:?} is not three numbers, x,y,z"));
    };
    let number = |n: &str| {
        n.trim()
            .parse::<f32>()
            .map_err(|_| format!("{n:?} in {text:?} is not a number"))
    };
    Ok([number(x)?, number(y)?, number(z)?])
}

/// Reads `all`, or `axis=low..high` for any of x, y and z, separated by commas. Either end can
/// be left open.
fn region(text: &str) -> Result<Region, String> {
    let mut region = Region::default();
    if text == "all" {
        return Ok(region);
    }
    let mut seen = [false; 3];
    for limit in text.split(',') {
        let refuse = || format!("{limit:?} is not a range on an axis, such as y=0.12..");
        let (axis, range) = limit.split_once('=').ok_or_else(refuse)?;
        let axis = match axis.trim() {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return Err(refuse()),
        };
        if std::mem::replace(&mut seen[axis], true) {
            return Err(format!("{text:?} limits an axis twice"));
        }
        let (low, high) = range.split_once("..").ok_or_else(refuse)?;
        let end = |end: &str| match end.trim() {
            "" => Ok(None),
            end => end.parse::<f32>().map(Some).map_err(|_| refuse()),
        };
        region.min[axis] = end(low)?;
        region.max[axis] = end(high)?;
    }
    Ok(region)
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, ValueEnum};

    use super::*;

    fn read(line: &str) -> Result<Launch, clap::Error> {
        Launch::try_parse_from(std::iter::once("distill").chain(line.split_whitespace()))
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Launch::command().debug_assert();
    }

    #[test]
    fn no_arguments_open_the_window_and_a_file_needs_a_command() {
        assert_eq!(read("").unwrap(), Launch { command: None });
        assert!(read("cow.distill").is_err());
    }

    /// The message names the actual mistake, and does not complain about some other argument.
    #[test]
    fn a_mistake_is_answered_with_what_is_wrong() {
        for (line, says) in [
            ("exprot cow.obj out", "'export'"),
            ("new --size -1", "from 0.001 to 1000000"),
            ("export cow.obj out --timeout -5", "--timeout"),
            ("measure cow.obj", "--volume"),
            ("measure cow.obj --step 1", "--volume"),
        ] {
            let error = read(line).unwrap_err().to_string();
            assert!(error.contains(says), "{line}: {error}");
            assert!(!error.contains("unexpected"), "{line}: {error}");
        }
    }

    #[test]
    fn new_starts_a_box_of_the_size_given_and_open_takes_a_file() {
        let size = |line| match read(line).unwrap().command {
            Some(LaunchCommand::New { size }) => size,
            other => panic!("not a new object: {other:?}"),
        };
        assert_eq!(size("new"), WorkBox::default().side());
        assert_eq!(size("new --size 3.5"), 3.5);
        for line in ["new --size 0", "new --size -1", "new --size NaN", "new 3"] {
            assert!(read(line).is_err(), "{line}");
        }
        assert_eq!(
            read("open cow.obj").unwrap().command,
            Some(LaunchCommand::Open {
                file: "cow.obj".into()
            })
        );
    }

    #[test]
    fn a_mesh_is_checked_by_its_file() {
        assert_eq!(
            read("mesh check cow.stl").unwrap().command,
            Some(LaunchCommand::Mesh(MeshCommand::Check {
                file: "cow.stl".into()
            }))
        );
        for line in ["mesh", "mesh check", "mesh cow.stl"] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn a_call_takes_a_method_and_perhaps_its_parameters() {
        assert_eq!(read("mcp").unwrap().command, Some(LaunchCommand::Mcp));
        for (line, given) in [
            ("call distill/status", "{}"),
            (
                "call distill/status {\"scripts\":true}",
                "{\"scripts\":true}",
            ),
        ] {
            let Some(LaunchCommand::Call {
                window,
                method,
                params,
            }) = read(line).unwrap().command
            else {
                panic!("not a call: {line}");
            };
            assert_eq!(window, None);
            assert_eq!((&*method, &*params), ("distill/status", given));
        }
        let line = "call --window 12 distill/status";
        assert!(matches!(
            read(line).unwrap().command,
            Some(LaunchCommand::Call { window: Some(window), .. }) if window == 12.into()
        ));
        for line in ["call", "call --window cow distill/status"] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn only_a_job_can_do_without_a_window() {
        for (line, headless) in [
            ("export cow.obj out", false),
            ("export cow.obj out --headless", true),
            ("measure --headless cow.obj --volume", true),
        ] {
            let Some(LaunchCommand::Job(job)) = read(line).unwrap().command else {
                panic!("not a job: {line}");
            };
            assert_eq!(job.object().headless, headless, "{line}");
        }
        for line in ["--headless", "new --headless", "open cow.obj --headless"] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn export_takes_a_file_a_folder_and_perhaps_a_name_slices_and_a_timeout() {
        assert_eq!(
            read("export --slices signed_distance cow.obj out --timeout 60")
                .unwrap()
                .command,
            Some(LaunchCommand::Job(Job::Export(ExportArgs {
                object: ObjectArgs {
                    file: "cow.obj".into(),
                    headless: false,
                    timeout: 60,
                },
                dir: "out".into(),
                name: None,
                format: MeshFormat::Stl,
                sharp_edges: false,
                slices: Some(SliceKind::SignedDistance),
                unzipped: false,
            })))
        );
        let line = "export cow.obj out --name bust --format obj --sharp-edges";
        let Some(LaunchCommand::Job(Job::Export(args))) = read(line).unwrap().command else {
            panic!("not an export");
        };
        assert_eq!(args.object.timeout, 300);
        assert_eq!(args.name.as_deref(), Some("bust"));
        assert_eq!(args.format, MeshFormat::Obj);
        assert!(args.sharp_edges);
    }

    #[test]
    fn measure_asks_for_what_its_flags_name_in_the_order_given() {
        let line = "measure cow.obj --shape --volume --step 1 --point 0,1,-2 --ray 0,10,0 0,-1,0 \
                    --extent all --point -1.5,0,0 --extent y=0.12..,x=-1..1 --ray -5,0,0 1,0,0";
        let Some(LaunchCommand::Job(Job::Measure(args))) = read(line).unwrap().command else {
            panic!("not a measurement");
        };
        assert_eq!(args.object.file, PathBuf::from("cow.obj"));
        assert_eq!(
            args.request(),
            MeasureParams {
                step: Some(1),
                volume: true,
                shape: true,
                points: vec![[0.0, 1.0, -2.0], [-1.5, 0.0, 0.0]],
                rays: vec![
                    Ray {
                        origin: [0.0, 10.0, 0.0],
                        direction: [0.0, -1.0, 0.0]
                    },
                    Ray {
                        origin: [-5.0, 0.0, 0.0],
                        direction: [1.0, 0.0, 0.0]
                    },
                ],
                extents: vec![
                    Region::default(),
                    Region {
                        min: [Some(-1.0), Some(0.12), None],
                        max: [Some(1.0), None, None],
                    },
                ],
            }
        );
    }

    #[test]
    fn a_region_limits_each_axis_at_most_once() {
        assert_eq!(region("z=..0").unwrap().max, [None, None, Some(0.0)]);
        assert_eq!(region("y=..").unwrap(), Region::default());
        for text in [
            "",
            "everywhere",
            "y=1",
            "w=0..1",
            "y=0..1,y=2..3",
            "x=a..1",
            "x=0..1,",
        ] {
            assert!(region(text).is_err(), "{text}");
        }
        for text in ["", "1,2", "1,2,3,4", "1,two,3"] {
            assert!(vector(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_command_missing_or_misnaming_something_is_refused() {
        for line in [
            "open",
            "export",
            "export cow.obj",
            "export cow.obj out --slices sideways",
            "export cow.obj out --unzipped",
            "export cow.obj out --format ply",
            "export cow.obj out --wait",
            "export cow.obj out --timeout soon",
            "export cow.obj bunny.obj out",
            "measure cow.obj --ray 0,0,0",
            "measure cow.obj --point 0,0",
            "measure cow.obj {\"volume\":true}",
            "run cow.obj --export out",
            "cow.obj export out",
        ] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn formats_and_slices_have_their_control_server_names() {
        fn alike<T: ValueEnum + serde::Serialize>() {
            for value in T::value_variants() {
                let name = value.to_possible_value().unwrap().get_name().to_string();
                assert_eq!(name, serde_json::to_value(value).unwrap());
            }
        }
        alike::<MeshFormat>();
        alike::<SliceKind>();
    }
}
