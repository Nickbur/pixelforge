//! The AI functions (spec 7). Every model runs on this computer through ONNX
//! Runtime; the models are files next to the program, and nothing here goes
//! online.

pub mod cutout;
pub mod inpaint;
pub mod restore;

use super::job::{Cancelled, Job};
use image::RgbaImage;
use ort::environment::Environment;
use ort::ep::{CPU, CoreML, DirectML, coreml};
use ort::session::builder::AutoDevicePolicy;
use ort::session::{RunOptions, Session};
use ort::value::Tensor as Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    CutoutPrecise,
    CutoutFast,
    Matting,
    ObjectSee,
    ObjectPoint,
    Inpaint,
    UpscalePhoto4,
    UpscalePhoto2,
    UpscaleDrawing,
    Denoise,
    Colorize,
}

/// Why a model gave nothing.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    Cancelled,
    /// What to tell the user.
    Told(String),
}

impl From<Cancelled> for Trouble {
    fn from(_: Cancelled) -> Trouble {
        Trouble::Cancelled
    }
}

/// Loaded models kept at hand; each takes from 50 MB to 2 GB of memory.
const KEPT: usize = 3;

impl Model {
    #[cfg(test)]
    pub const ALL: [Model; 11] = [
        Model::CutoutPrecise,
        Model::CutoutFast,
        Model::Matting,
        Model::ObjectSee,
        Model::ObjectPoint,
        Model::Inpaint,
        Model::UpscalePhoto4,
        Model::UpscalePhoto2,
        Model::UpscaleDrawing,
        Model::Denoise,
        Model::Colorize,
    ];

    pub fn file(self) -> &'static str {
        match self {
            Model::CutoutPrecise => "cutout-precise.onnx",
            Model::CutoutFast => "cutout-fast.onnx",
            Model::Matting => "matting.onnx",
            Model::ObjectSee => "object-see.onnx",
            Model::ObjectPoint => "object-point.onnx",
            Model::Inpaint => "inpaint.onnx",
            Model::UpscalePhoto4 => "upscale-x4plus.onnx",
            Model::UpscalePhoto2 => "upscale-x2plus.onnx",
            Model::UpscaleDrawing => "upscale-anime.onnx",
            Model::Denoise => "denoise.onnx",
            Model::Colorize => "colorize.onnx",
        }
    }

    /// Where the file is, when it is there: in the program's own folder, or in
    /// the resources of its bundle.
    fn path(self) -> Option<PathBuf> {
        let mut folders = Vec::new();
        if let Ok(program) = std::env::current_exe()
            && let Some(folder) = program.parent()
        {
            folders.push(folder.join("models"));
            folders.push(folder.join("../Resources/models"));
        }
        if cfg!(debug_assertions) {
            folders.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models"));
        }
        folders
            .into_iter()
            .map(|folder| folder.join(self.file()))
            .find(|path| path.is_file())
    }

    /// Whether everything the model needs is on this computer: a test without
    /// the models has nothing to check.
    #[cfg(test)]
    pub fn is_there(self) -> bool {
        RUNTIME.is_some() && self.path().is_some()
    }

    /// These run many times faster on the graphics card, measured on each
    /// system. Core ML on macOS speeds up the upscalers only. DirectML on
    /// Windows speeds up the rest as well, except LaMa, which it can't run, and
    /// DDColor, which it can't load.
    fn likes_graphics(self) -> bool {
        if cfg!(windows) {
            !matches!(self, Model::Inpaint | Model::Colorize)
        } else {
            matches!(
                self,
                Model::UpscalePhoto4 | Model::UpscalePhoto2 | Model::UpscaleDrawing
            )
        }
    }
}

/// DirectML, which the Windows runtime opens by its name alone the first time a
/// model asks for the graphics card. Where the program's folder has no copy, as
/// for the tests in target's deps folder, Windows would take the old one in
/// System32; opened here first, the name means the copy next to the runtime.
#[cfg(windows)]
static DIRECTML: LazyLock<Option<libloading::Library>> =
    LazyLock::new(|| crate::picture::native::open("onnxruntime", "DirectML"));

/// ONNX Runtime, found and opened once.
static RUNTIME: LazyLock<Option<Environment>> = LazyLock::new(|| {
    #[cfg(windows)]
    LazyLock::force(&DIRECTML);
    let name = if cfg!(windows) {
        "onnxruntime"
    } else {
        "libonnxruntime"
    };
    let path = crate::picture::native::find("onnxruntime", name)?;
    ort::init_from(&path)
        .map_err(|e| e.to_string())
        .and_then(|builder| {
            let builder = builder.with_telemetry(false);
            builder.build().map_err(|e| e.to_string())
        })
        .inspect_err(|e| log::error!("cannot open {}: {e}", path.display()))
        .ok()
});

/// A model in memory, and whether it runs on the graphics card.
type Loaded = (Model, bool, Arc<Mutex<Session>>);

static LOADED: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());

/// The models the graphics card failed to load or to run, out of its memory
/// most likely. They stay on the processor until the models are let go.
static REFUSED: Mutex<Vec<Model>> = Mutex::new(Vec::new());

fn refused() -> std::sync::MutexGuard<'static, Vec<Model>> {
    REFUSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Why a model gave nothing, before it is told: what failed on the graphics
/// card can still be tried on the processor.
enum Refusal {
    Trouble(Trouble),
    Load(ort::Error),
    Run(ort::Error),
}

impl From<Trouble> for Refusal {
    fn from(trouble: Trouble) -> Refusal {
        Refusal::Trouble(trouble)
    }
}

impl From<Cancelled> for Refusal {
    fn from(_: Cancelled) -> Refusal {
        Refusal::Trouble(Trouble::Cancelled)
    }
}

fn session(model: Model, graphics: bool) -> Result<Arc<Mutex<Session>>, Refusal> {
    let mut loaded = LOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(at) = loaded
        .iter()
        .position(|(of, on, _)| *of == model && *on == graphics)
    {
        // The one used last goes last.
        let found = loaded.remove(at);
        let session = found.2.clone();
        loaded.push(found);
        return Ok(session);
    }
    let missing = || {
        Trouble::Told(format!(
            "The file {} is missing from Pixelforge's models folder: install Pixelforge again",
            model.file()
        ))
    };
    let Some(runtime) = RUNTIME.as_ref() else {
        return Err(Trouble::Told(
            "ONNX Runtime is missing from Pixelforge's folder: install Pixelforge again".into(),
        )
        .into());
    };
    let path = model.path().ok_or_else(missing)?;
    let load = || -> ort::Result<Session> {
        let provider = if !graphics {
            CPU::default().build()
        } else if cfg!(windows) {
            DirectML::default().build()
        } else {
            CoreML::default()
                .with_model_format(coreml::ModelFormat::MLProgram)
                .with_compute_units(coreml::ComputeUnits::CPUAndGPU)
                .with_static_input_shapes(true)
                .build()
        };
        // Left to itself the runtime adds accelerators of its own choice, and
        // loading one of the models takes ten seconds instead of a half.
        let mut builder = Session::builder(runtime)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)?
            .with_execution_providers([provider])?;
        // ONNX Runtime 1.24, the last one with DirectML, can't load the
        // half-precision ViTMatte once it fuses the model's layer norms; 1.32
        // on macOS can.
        if cfg!(windows) && model == Model::Matting {
            builder = builder.with_disabled_optimizers("SimplifiedLayerNormFusion")?;
        }
        builder.commit_from_file(&path)
    };
    let session = load().map_err(|e| {
        log::error!("cannot load {}: {e}", path.display());
        Refusal::Load(e)
    })?;
    let session = Arc::new(Mutex::new(session));
    loaded.push((model, graphics, session.clone()));
    if loaded.len() > KEPT {
        loaded.remove(0);
    }
    Ok(session)
}

/// Let go of the models in memory and of what they last saw. The graphics card
/// gets another chance with those it refused.
pub fn unload() {
    LOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    refused().clear();
    cutout::forget();
}

/// Numbers for a model, or from one.
#[derive(Clone, Debug)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

#[derive(Clone)]
pub enum Input {
    Numbers(Tensor),
    Labels(Vec<usize>, Vec<i64>),
}

impl From<Tensor> for Input {
    fn from(tensor: Tensor) -> Input {
        Input::Numbers(tensor)
    }
}

/// Run a model once. Cancelling stops it in the middle of its work.
pub fn run(
    model: Model,
    inputs: Vec<(&'static str, Input)>,
    job: &Job,
) -> Result<Vec<Tensor>, Trouble> {
    let graphics = model.likes_graphics() && !refused().contains(&model);
    run_on(model, graphics, inputs, job)
}

/// `run` on the graphics card or the processor. What the card fails to load or
/// to run, the processor does over.
fn run_on(
    model: Model,
    graphics: bool,
    inputs: Vec<(&'static str, Input)>,
    job: &Job,
) -> Result<Vec<Tensor>, Trouble> {
    let spare = graphics.then(|| inputs.clone());
    let made = match (attempt(model, graphics, inputs, job), spare) {
        (Err(Refusal::Load(e) | Refusal::Run(e)), Some(inputs)) => {
            log::warn!("{} goes to the processor: {e}", model.file());
            refused().push(model);
            LOADED
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .retain(|(of, on, _)| !(*of == model && *on));
            attempt(model, false, inputs, job)
        }
        (made, _) => made,
    };
    made.map_err(|refusal| match refusal {
        Refusal::Trouble(trouble) => trouble,
        Refusal::Load(_) => Trouble::Told(format!(
            "The file {} can't be loaded: install Pixelforge again",
            model.file()
        )),
        Refusal::Run(_) => Trouble::Told(
            "The AI model couldn't finish: there may be too little free memory".into(),
        ),
    })
}

fn attempt(
    model: Model,
    graphics: bool,
    inputs: Vec<(&'static str, Input)>,
    job: &Job,
) -> Result<Vec<Tensor>, Refusal> {
    job.check()?;
    let session = session(model, graphics)?;
    job.check()?;
    let failed = |e: ort::Error| {
        log::error!("{} failed: {e}", model.file());
        Refusal::Run(e)
    };
    let mut fed = Vec::with_capacity(inputs.len());
    for (name, input) in inputs {
        let value = match input {
            Input::Numbers(tensor) => {
                Value::from_array((tensor.shape, tensor.data)).map(|value| value.into_dyn())
            }
            Input::Labels(shape, data) => {
                Value::from_array((shape, data)).map(|value| value.into_dyn())
            }
        };
        fed.push((name, value.map_err(failed)?));
    }
    let options = Arc::new(RunOptions::new().map_err(failed)?);
    let over = Arc::new(AtomicBool::new(false));
    let watch = std::thread::spawn({
        let (options, over, job) = (options.clone(), over.clone(), job.clone());
        move || {
            while !over.load(Ordering::Relaxed) {
                if job.check().is_err() {
                    let _ = options.terminate();
                    return;
                }
                std::thread::park_timeout(Duration::from_millis(50));
            }
        }
    });
    let mut session = session
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let made = session
        .run_with_options(fed, &*options)
        .and_then(|outputs| {
            outputs
                .iter()
                .map(|(_, value)| {
                    let (shape, data) = value.try_extract_tensor::<f32>()?;
                    Ok(Tensor {
                        shape: shape.iter().map(|side| *side as usize).collect(),
                        data: data.to_vec(),
                    })
                })
                .collect::<ort::Result<Vec<_>>>()
        });
    over.store(true, Ordering::Relaxed);
    watch.thread().unpark();
    let _ = watch.join();
    job.check()?;
    made.map_err(failed)
}

/// Numbers laid out by planes: how a network wants its colours.
pub fn planes(pixels: &RgbaImage, mean: [f32; 3], spread: [f32; 3]) -> Tensor {
    let (width, height) = (pixels.width() as usize, pixels.height() as usize);
    let mut data = Vec::with_capacity(width * height * 3);
    for channel in 0..3 {
        data.extend(
            pixels
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| (f32::from(pixel[channel]) / 255. - mean[channel]) / spread[channel]),
        );
    }
    Tensor {
        shape: vec![1, 3, height, width],
        data,
    }
}

/// The mean and the spread of the photos most networks learned from.
pub const USUAL: ([f32; 3], [f32; 3]) = ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]);

/// Scale a plane of numbers, smoothly.
pub fn stretched(data: &[f32], from: (usize, usize), to: (usize, usize)) -> Vec<f32> {
    use rayon::prelude::*;
    if from == to {
        return data.to_vec();
    }
    let (width, height) = from;
    let at = |index: usize, out: usize, side: usize| {
        let place = (index as f32 + 0.5) * side as f32 / out as f32 - 0.5;
        let place = place.clamp(0., side as f32 - 1.);
        let first = place.floor() as usize;
        (first, (first + 1).min(side - 1), place - first as f32)
    };
    (0..to.1)
        .into_par_iter()
        .flat_map_iter(|y| {
            let (top, bottom, down) = at(y, to.1, height);
            (0..to.0).map(move |x| {
                let (left, right, across) = at(x, to.0, width);
                let row = |row: usize| {
                    let start = row * width;
                    data[start + left] * (1. - across) + data[start + right] * across
                };
                row(top) * (1. - down) + row(bottom) * down
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_has_its_own_file() {
        let mut files: Vec<_> = Model::ALL.iter().map(|model| model.file()).collect();
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), Model::ALL.len());
    }

    #[test]
    fn planes_are_stretched_smoothly() {
        let ramp = [0., 1., 2., 3.];
        let wide = stretched(&ramp, (4, 1), (8, 2));
        assert_eq!(wide.len(), 16);
        assert!(wide[..8].is_sorted());
        assert_eq!((wide[0], wide[7]), (0., 3.));
        assert_eq!(stretched(&ramp, (2, 2), (2, 2)), ramp);
    }

    #[cfg(windows)]
    #[test]
    fn the_runtime_runs_on_its_own_directml() {
        if RUNTIME.is_some() {
            assert!(DIRECTML.is_some(), "DirectML.dll next to onnxruntime.dll");
        }
    }

    #[cfg(windows)]
    #[test]
    fn what_directml_fails_the_processor_does() {
        let job = Job::default();
        let grey = |planes: usize| Tensor {
            shape: vec![1, planes, 512, 512],
            data: vec![0.5; planes * 512 * 512],
        };
        if Model::Colorize.is_there() {
            // DirectML can't load DDColor.
            let made = run_on(Model::Colorize, true, vec![("image", grey(3).into())], &job);
            assert_eq!(made.unwrap()[0].shape, [1, 2, 512, 512]);
            // With four planes instead of three the processor fails as well.
            let made = run_on(Model::Colorize, true, vec![("image", grey(4).into())], &job);
            let told = "The AI model couldn't finish: there may be too little free memory";
            assert_eq!(made.unwrap_err(), Trouble::Told(told.into()));
        }
        if Model::Inpaint.is_there() {
            // It loads LaMa but can't run it.
            let inputs = vec![("image", grey(3).into()), ("mask", grey(1).into())];
            let made = run_on(Model::Inpaint, true, inputs, &job);
            assert_eq!(made.unwrap()[0].shape, [1, 3, 512, 512]);
        }
    }

    #[test]
    fn a_cancelled_job_runs_no_model() {
        let job = Job::default();
        job.cancel();
        assert_eq!(
            run(Model::Matting, Vec::new(), &job).unwrap_err(),
            Trouble::Cancelled
        );
        unload();
    }
}
