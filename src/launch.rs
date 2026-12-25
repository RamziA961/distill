//! What the app is asked to do from the command line: what to open, and a job to do on it,
//! such as exporting its result, in the window or without one.

use std::path::PathBuf;

use clap::{ArgGroup, Parser, Subcommand, ValueEnum};
use distill_bevy::WorkBox;
use distill_protocol::{MeasureParams, MeshFormat, Ray, Region, SliceKind};

/// Runs shader steps over a mesh's signed distance field, and exports the result.
///
/// The result is written as a mesh or as PNG slices. An object can also start from nothing,
/// its steps adding the shapes.
///
/// Every command opens the window; with no command it opens with nothing in it. `export` and
/// `measure` do without the window, and exit once done, with `--headless`.
#[derive(Parser, Debug, PartialEq)]
#[command(name = "distill", version)]
pub struct Launch {
    #[command(subcommand)]
    pub command: Option<LaunchCommand>,
}

#[derive(Subcommand, Clone, Debug, PartialEq)]
pub enum LaunchCommand {
    /// Starts an object with no mesh, whose steps add its shapes.
    New {
        /// The side of the box to work in, in model units: about the model's size is best.
        #[arg(
            long,
            value_parser = work_box,
            default_value_t = WorkBox::default().side(),
            allow_negative_numbers = true
        )]
        size: f32,
    },
    /// Opens a .distill.ron object, or an OBJ, STL or glTF mesh as an object with no steps.
    Open { file: PathBuf },
    #[command(flatten)]
    Job(Job),
}

/// Something to do on an object once its pipeline has run. It fails, saying why on stderr, if
/// a step that is on does not compile or run.
#[derive(Subcommand, Clone, Debug, PartialEq)]
pub enum Job {
    /// Writes the result as a mesh, and as PNG slices if asked for.
    ///
    /// The mesh is written as OBJ and as STL, or as one of them. Prints each file written, one a
    /// line, or the folder for unzipped slices; writes nothing if anything fails.
    Export(ExportArgs),
    /// Measures the result.
    ///
    /// Prints the answer as one line of JSON, as the control server's `distill/measure` gives
    /// it.
    Measure(MeasureArgs),
}

impl Job {
    /// The object it is done on.
    pub fn object(&self) -> &ObjectArgs {
        match self {
            Self::Export(args) => &args.object,
            Self::Measure(args) => &args.object,
        }
    }
}

/// What every job takes: the object, whether to do without a window, and how long its
/// pipeline may take.
#[derive(clap::Args, Clone, Debug, PartialEq)]
pub struct ObjectArgs {
    /// The .distill.ron object, or an OBJ, STL or glTF mesh as an object with no steps.
    pub file: PathBuf,
    /// Opens no window, and exits once done: with 0, or 1 if anything failed.
    #[arg(long)]
    pub headless: bool,
    /// How many seconds the pipeline may take to run before the job is given up.
    #[arg(
        long,
        value_name = "SECONDS",
        default_value_t = 300,
        allow_negative_numbers = true
    )]
    pub timeout: u64,
}

/// Writing the result.
#[derive(clap::Args, Clone, Debug, PartialEq)]
pub struct ExportArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// The folder to write into, made if missing.
    pub dir: PathBuf,
    /// What to name the files written, without an extension. By default the object's file
    /// name without its extension, such as `cow`.
    #[arg(long)]
    pub name: Option<String>,
    /// Writes the mesh in this format alone. By default as OBJ and as STL, a file of each.
    #[arg(long, value_name = "FORMAT")]
    pub format: Option<Format>,
    /// Writes a PNG for each layer of the grid too, showing this, together in a zip.
    #[arg(long, value_name = "KIND")]
    pub slices: Option<Slices>,
    /// Writes each slice as a file of its own, rather than in a zip.
    #[arg(long, requires = "slices")]
    pub unzipped: bool,
}

/// Measuring the result. Each flag asks one thing, and each but `--shape`, `--volume` and `--step`
/// may be given again for more; the answer lists them in the order given. At least one must
/// ask something.
#[derive(clap::Args, Clone, Debug, PartialEq)]
#[command(group = ArgGroup::new("asked")
    .args(["shape", "volume", "points", "rays", "extents"])
    .required(true)
    .multiple(true))]
pub struct MeasureArgs {
    #[command(flatten)]
    pub object: ObjectArgs,
    /// Measures the model as this step, counted from 0, leaves it, rather than the
    /// pipeline's result.
    #[arg(long, allow_negative_numbers = true)]
    pub step: Option<usize>,
    /// What the solid is like as a whole: its pieces, what it rests on, and its size at
    /// heights from bottom to top.
    #[arg(long)]
    pub shape: bool,
    /// The solid's volume, in cubic model units.
    #[arg(long)]
    pub volume: bool,
    /// The distance to the surface at a point, negative inside.
    #[arg(long = "point", value_name = "X,Y,Z", value_parser = vector, allow_hyphen_values = true)]
    pub points: Vec<[f32; 3]>,
    /// Every place a ray crosses the surface, nearest first, with the surface's normal
    /// there. The direction need not be of unit length.
    #[arg(
        long = "ray",
        num_args = 2,
        value_names = ["ORIGIN", "DIRECTION"],
        value_parser = vector,
        allow_hyphen_values = true
    )]
    pub rays: Vec<[f32; 3]>,
    /// The box around the solid within a region: `all`, or a range on each axis that
    /// limits it, either end left open, such as `y=0.12..` (everything above 0.12) or
    /// `x=-1..1,z=..0`.
    #[arg(long = "extent", value_name = "REGION", value_parser = region, allow_hyphen_values = true)]
    pub extents: Vec<Region>,
}

impl MeasureArgs {
    /// The request, as the control server's `distill/measure` takes it.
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

/// The side of a work box, within what one can be.
fn work_box(text: &str) -> Result<f32, String> {
    let size: f32 = text
        .parse()
        .map_err(|_| format!("{text:?} is not a number"))?;
    let sides = WorkBox::SIDES;
    if sides.contains(&size) {
        Ok(size)
    } else {
        Err(format!(
            "it must be from {} to {}",
            sides.start(),
            sides.end()
        ))
    }
}

/// `x,y,z`.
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

/// `all`, or `axis=low..high` for any of x, y and z, separated by commas, either end left
/// open.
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

/// A mesh's file format, named as the control server names it.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
#[value(rename_all = "snake_case")]
pub enum Format {
    /// Binary STL, as slicers for 3D printers read.
    Stl,
    /// Wavefront OBJ, as text.
    Obj,
}

impl From<Format> for MeshFormat {
    fn from(format: Format) -> Self {
        match format {
            Format::Stl => MeshFormat::Stl,
            Format::Obj => MeshFormat::Obj,
        }
    }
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
    use strum::IntoEnumIterator;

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
        assert!(read("cow.distill.ron").is_err());
    }

    /// What is wrong is named, not hidden behind an argument taken for something else.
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
                format: None,
                slices: Some(Slices::SignedDistance),
                unzipped: false,
            })))
        );
        let line = "export cow.obj out --name bust --format stl";
        let Some(LaunchCommand::Job(Job::Export(args))) = read(line).unwrap().command else {
            panic!("not an export");
        };
        assert_eq!(args.object.timeout, 300);
        assert_eq!(args.name.as_deref(), Some("bust"));
        assert_eq!(args.format, Some(Format::Stl));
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
    fn every_kind_of_slice_has_its_control_server_name() {
        for slices in Slices::value_variants() {
            let name = slices.to_possible_value().unwrap().get_name().to_string();
            let kind = SliceKind::from(*slices);
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(name, json);
        }
        assert_eq!(Slices::value_variants().len(), SliceKind::iter().count());
    }
}
