//! Kamery USB (UVC) przez bibliotekę `nokhwa` (ADR 0022 §2).

use schemars::JsonSchema;
use serde::Serialize;

use crate::config::{Control, Setting};
use crate::frame::{Pixels, Raw};
use crate::stream::{read_picture, Feed};

/// Kamera próbna do testów: obraz z pliku o tej ścieżce i udawane regulacje.
const FAKE_ENV: &str = "BURNCRAFT_FAKE_CAMERA";
const FAKE_ID: &str = "burncraft-fake-camera";

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct UsbCamera {
    pub id: String,
    pub name: String,
}

pub(crate) fn is_fake(device: &str) -> bool {
    device == FAKE_ID
}

/// Kamery podłączone do komputera.
pub fn devices() -> Result<Vec<UsbCamera>, String> {
    let mut v = Vec::new();
    if std::env::var_os(FAKE_ENV).is_some() {
        v.push(UsbCamera {
            id: FAKE_ID.into(),
            name: "Kamera próbna".into(),
        });
    }
    #[cfg(feature = "usb")]
    v.extend(real::devices()?);
    Ok(v)
}

pub(crate) fn open(device: &str, size: Option<[u32; 2]>) -> Result<Box<dyn Feed>, String> {
    if is_fake(device) {
        let path = std::env::var(FAKE_ENV).map_err(|_| "brak kamery próbnej".to_string())?;
        return Ok(Box::new(Fake {
            path,
            exposure: Setting {
                value: 0,
                auto: true,
            },
            white: Setting {
                value: 4600,
                auto: true,
            },
            focus: Setting {
                value: 0,
                auto: true,
            },
        }));
    }
    #[cfg(feature = "usb")]
    return real::open(device, size);
    #[cfg(not(feature = "usb"))]
    {
        let _ = size;
        Err("ta wersja programu nie obsługuje kamer USB".into())
    }
}

struct Fake {
    path: String,
    exposure: Setting,
    white: Setting,
    focus: Setting,
}

impl Feed for Fake {
    fn next(&mut self) -> Result<Raw, String> {
        let mut f = read_picture(&self.path)?
            .frame()
            .map_err(|e| e.to_string())?;
        let light = if self.exposure.auto {
            1.0
        } else {
            2f32.powi(self.exposure.value as i32)
        };
        let warm = if self.white.auto {
            1.0
        } else {
            self.white.value as f32 / 4600.0
        };
        let gain = [light * warm, light, light / warm];
        for (i, v) in f.rgb.iter_mut().enumerate() {
            *v = (f32::from(*v) * gain[i % 3]) as u8;
        }
        Ok(Raw {
            w: f.w,
            h: f.h,
            pixels: Pixels::Rgb,
            data: f.rgb,
        })
    }

    fn controls(&mut self) -> Vec<Control> {
        let c = |name: &str, s: Setting, min, max, step, default| Control {
            name: name.into(),
            value: s.value,
            min,
            max,
            step,
            default,
            auto: Some(s.auto),
        };
        vec![
            c("exposure", self.exposure, -8, 2, 1, 0),
            c("white_balance", self.white, 2800, 6500, 10, 4600),
            c("focus", self.focus, 0, 250, 5, 0),
        ]
    }

    fn sizes(&mut self) -> Vec<[u32; 2]> {
        vec![[1920, 1080], [1280, 720]]
    }

    fn set(&mut self, name: &str, s: Setting) -> Result<(), String> {
        let c = self
            .controls()
            .into_iter()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("kamera nie ma regulacji {name}"))?;
        if !s.auto && !(c.min..=c.max).contains(&s.value) {
            return Err(format!("{name}: {}–{}", c.min, c.max));
        }
        match name {
            "exposure" => self.exposure = s,
            "white_balance" => self.white = s,
            _ => self.focus = s,
        }
        Ok(())
    }
}

#[cfg(feature = "usb")]
mod real {
    use nokhwa::utils::{
        ApiBackend, CameraFormat, CameraInfo, FrameFormat, RequestedFormat, RequestedFormatType,
    };
    use nokhwa::Camera;

    use super::*;

    fn text(e: impl std::fmt::Display) -> String {
        format!("kamera USB: {e}")
    }

    /// Na Linuksie i Windows identyfikatorem jest adres urządzenia; gdy go nie ma — numer.
    fn id_of(i: &CameraInfo) -> String {
        let m = i.misc();
        if m.trim().is_empty() || cfg!(target_os = "linux") {
            format!("index:{}", i.index())
        } else {
            m
        }
    }

    fn query() -> Result<Vec<CameraInfo>, String> {
        #[cfg(target_os = "macos")]
        nokhwa::nokhwa_initialize(|_| {});
        nokhwa::query(ApiBackend::Auto).map_err(text)
    }

    pub fn devices() -> Result<Vec<UsbCamera>, String> {
        // własny wątek: biblioteka włącza COM w trybie, który mógłby kolidować z wywołującym
        std::thread::spawn(|| {
            #[cfg(windows)]
            let _com = super::win::Com::start()?;
            Ok(query()?
                .iter()
                .map(|i| UsbCamera {
                    id: id_of(i),
                    name: i.human_name(),
                })
                .collect())
        })
        .join()
        .map_err(|_| text("błąd biblioteki kamer"))?
    }

    struct Usb {
        cam: Camera,
        sizes: Vec<[u32; 2]>,
        #[cfg(windows)]
        controls: Option<super::win::Controls>,
        // zwalniane na końcu, po kamerze
        #[cfg(windows)]
        _com: super::win::Com,
    }

    const FORMATS: [FrameFormat; 6] = [
        FrameFormat::MJPEG,
        FrameFormat::YUYV,
        FrameFormat::NV12,
        FrameFormat::RAWRGB,
        FrameFormat::RAWBGR,
        FrameFormat::GRAY,
    ];

    /// Żądana rozdzielczość albo największa, która daje co najmniej 5 klatek na sekundę.
    fn choose(all: &[CameraFormat], size: Option<[u32; 2]>) -> Option<CameraFormat> {
        let rank = |f: &CameraFormat| {
            let r = f.resolution();
            let kind = FORMATS.iter().position(|k| *k == f.format());
            (
                f.frame_rate() >= 5,
                u64::from(r.width()) * u64::from(r.height()),
                std::cmp::Reverse(kind),
                f.frame_rate().min(30),
            )
        };
        all.iter()
            .filter(|f| {
                let r = f.resolution();
                size.is_none_or(|s| s == [r.width(), r.height()])
            })
            .max_by_key(|f| rank(f))
            .copied()
    }

    pub fn open(device: &str, size: Option<[u32; 2]>) -> Result<Box<dyn Feed>, String> {
        #[cfg(windows)]
        let com = super::win::Com::start()?;
        let list = query()?;
        let info = list
            .iter()
            .find(|i| id_of(i) == device)
            .or_else(|| list.iter().find(|i| i.human_name() == device))
            .ok_or("kamera USB nie jest podłączona albo jest wyłączona w systemie")?;
        let any = RequestedFormat::with_formats(RequestedFormatType::None, &FORMATS);
        let mut cam = Camera::new(info.index().clone(), any).map_err(text)?;
        let all = cam.compatible_camera_formats().map_err(text)?;
        let f = choose(&all, size).ok_or_else(|| match size {
            Some([w, h]) => format!("kamera USB nie ma rozdzielczości {w} × {h}"),
            None => text("brak obsługiwanego formatu obrazu"),
        })?;
        if cam.camera_format() != f {
            let exact = RequestedFormat::with_formats(RequestedFormatType::Exact(f), &FORMATS);
            cam.set_camera_requset(exact).map_err(text)?;
        }
        cam.open_stream().map_err(text)?;
        let mut sizes: Vec<[u32; 2]> = all
            .iter()
            .map(|f| [f.resolution().width(), f.resolution().height()])
            .collect();
        sizes.sort_by_key(|s| std::cmp::Reverse((u64::from(s[0]) * u64::from(s[1]), s[0])));
        sizes.dedup();
        let mut u = Usb {
            cam,
            sizes,
            #[cfg(windows)]
            controls: super::win::Controls::open(&info.misc()).ok(),
            #[cfg(windows)]
            _com: com,
        };
        // pierwsze klatki są ciemne, zanim zadziała automatyczna ekspozycja
        for _ in 0..5 {
            u.next()?;
        }
        Ok(Box::new(u))
    }

    impl Feed for Usb {
        fn next(&mut self) -> Result<Raw, String> {
            let b = self.cam.frame().map_err(text)?;
            let r = b.resolution();
            let pixels = match b.source_frame_format() {
                FrameFormat::MJPEG => return Ok(Raw::encoded(b.buffer().to_vec())),
                FrameFormat::YUYV => Pixels::Yuyv,
                FrameFormat::NV12 => Pixels::Nv12,
                FrameFormat::GRAY => Pixels::Gray,
                FrameFormat::RAWRGB => Pixels::Rgb,
                FrameFormat::RAWBGR => Pixels::Bgr,
            };
            Ok(Raw {
                w: r.width(),
                h: r.height(),
                pixels,
                data: b.buffer().to_vec(),
            })
        }

        fn sizes(&mut self) -> Vec<[u32; 2]> {
            self.sizes.clone()
        }

        #[cfg(windows)]
        fn controls(&mut self) -> Vec<Control> {
            self.controls.as_ref().map_or_else(Vec::new, |c| c.list())
        }

        #[cfg(windows)]
        fn set(&mut self, name: &str, s: Setting) -> Result<(), String> {
            self.controls
                .as_ref()
                .ok_or("ta kamera nie udostępnia regulacji")?
                .set(name, s)
        }

        #[cfg(not(windows))]
        fn controls(&mut self) -> Vec<Control> {
            use nokhwa::utils::ControlValueDescription as D;
            let Ok(all) = self.cam.camera_controls() else {
                return Vec::new();
            };
            all.iter()
                .filter_map(|c| {
                    let (min, max, value, step, default) = match c.description() {
                        D::IntegerRange {
                            min,
                            max,
                            value,
                            step,
                            default,
                        } => (*min, *max, *value, *step, *default),
                        D::Boolean { value, default } => {
                            (0, 1, i64::from(*value), 1, i64::from(*default))
                        }
                        _ => return None,
                    };
                    Some(Control {
                        name: name_of(c),
                        value,
                        min,
                        max,
                        step: step.max(1),
                        default,
                        auto: None,
                    })
                })
                .collect()
        }

        #[cfg(not(windows))]
        fn set(&mut self, name: &str, s: Setting) -> Result<(), String> {
            use nokhwa::utils::{ControlValueDescription as D, ControlValueSetter as V};
            if s.auto {
                return Err(format!(
                    "{name}: tryb automatyczny jest w tej kamerze osobną regulacją"
                ));
            }
            let all = self.cam.camera_controls().map_err(text)?;
            let c = all
                .iter()
                .find(|c| name_of(c) == name)
                .ok_or_else(|| format!("kamera nie ma regulacji {name}"))?;
            let v = match c.description() {
                D::Boolean { .. } => V::Boolean(s.value != 0),
                _ => V::Integer(s.value),
            };
            self.cam.set_camera_control(c.control(), v).map_err(text)
        }
    }

    /// Nazwa regulacji: wspólna dla znanych, a dla pozostałych taka, jaką podaje sterownik.
    #[cfg(not(windows))]
    fn name_of(c: &nokhwa::utils::CameraControl) -> String {
        use nokhwa::utils::KnownCameraControl as K;
        match c.control() {
            K::Exposure => "exposure".into(),
            K::WhiteBalance => "white_balance".into(),
            K::Focus => "focus".into(),
            K::BacklightComp => "backlight".into(),
            K::Other(_) => c
                .name()
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("_"),
            k => k.to_string().to_lowercase(),
        }
    }

    #[cfg(test)]
    mod tests {
        use nokhwa::utils::Resolution;

        use super::*;

        #[test]
        fn req_12_001_picks_the_largest_usable_format() {
            let f = |w, h, k, fps| CameraFormat::new(Resolution::new(w, h), k, fps);
            let all = [
                f(640, 480, FrameFormat::YUYV, 30),
                f(3840, 2160, FrameFormat::YUYV, 1),
                f(1920, 1080, FrameFormat::YUYV, 5),
                f(1920, 1080, FrameFormat::MJPEG, 30),
            ];
            assert_eq!(choose(&all, None), Some(all[3]));
            assert_eq!(choose(&all, Some([640, 480])), Some(all[0]));
            assert_eq!(choose(&all, Some([100, 100])), None);
        }
    }
}

/// Regulacje w Windows bezpośrednio przez Media Foundation: biblioteka nie potrafi przełączyć
/// ustawienia z trybu automatycznego na ręczny.
#[cfg(all(windows, feature = "usb"))]
mod win {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::Media::DirectShow::{
        CameraControl_Exposure, CameraControl_Flags_Auto, CameraControl_Flags_Manual,
        CameraControl_Focus, IAMCameraControl, IAMVideoProcAmp, VideoProcAmp_BacklightCompensation,
        VideoProcAmp_Brightness, VideoProcAmp_Contrast, VideoProcAmp_Flags_Auto,
        VideoProcAmp_Flags_Manual, VideoProcAmp_Gain, VideoProcAmp_Gamma, VideoProcAmp_Saturation,
        VideoProcAmp_Sharpness, VideoProcAmp_WhiteBalance,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaSource, MFCreateAttributes, MFCreateDeviceSource, MFShutdown, MFStartup,
        MFSTARTUP_NOSOCKET, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    use super::*;

    /// COM i Media Foundation włączone w bieżącym wątku.
    pub struct Com(std::marker::PhantomData<*const ()>);

    impl Com {
        pub fn start() -> Result<Com, String> {
            // SAFETY: każde udane włączenie ma parę w `Drop`, w tym samym wątku (typ nie jest Send).
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                    .ok()
                    .map_err(|e| format!("COM: {e}"))?;
                if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                    CoUninitialize();
                    return Err(format!("Media Foundation: {e}"));
                }
            }
            Ok(Com(std::marker::PhantomData))
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: para do wywołań w `start`.
            unsafe {
                let _ = MFShutdown();
                CoUninitialize();
            }
        }
    }

    pub struct Controls {
        source: IMFMediaSource,
        camera: Option<IAMCameraControl>,
        image: Option<IAMVideoProcAmp>,
    }

    /// Nazwa, numer i czy należy do sterowania kamerą (a nie obrazem).
    fn table() -> [(&'static str, i32, bool); 10] {
        [
            ("exposure", CameraControl_Exposure.0, true),
            ("focus", CameraControl_Focus.0, true),
            ("white_balance", VideoProcAmp_WhiteBalance.0, false),
            ("brightness", VideoProcAmp_Brightness.0, false),
            ("contrast", VideoProcAmp_Contrast.0, false),
            ("saturation", VideoProcAmp_Saturation.0, false),
            ("sharpness", VideoProcAmp_Sharpness.0, false),
            ("gamma", VideoProcAmp_Gamma.0, false),
            ("gain", VideoProcAmp_Gain.0, false),
            ("backlight", VideoProcAmp_BacklightCompensation.0, false),
        ]
    }

    impl Controls {
        pub fn open(link: &str) -> Result<Controls, String> {
            // SAFETY: wywołania COM na żywych interfejsach; wątek ma włączone COM (`Com`).
            unsafe {
                let mut a = None;
                MFCreateAttributes(&mut a, 2).map_err(|e| e.to_string())?;
                let a = a.ok_or("Media Foundation: brak atrybutów")?;
                a.SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
                .map_err(|e| e.to_string())?;
                a.SetString(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                    &HSTRING::from(link),
                )
                .map_err(|e| e.to_string())?;
                let source = MFCreateDeviceSource(&a).map_err(|e| e.to_string())?;
                Ok(Controls {
                    camera: source.cast().ok(),
                    image: source.cast().ok(),
                    source,
                })
            }
        }

        fn read(&self, name: &str, id: i32, camera: bool) -> Option<Control> {
            let (mut min, mut max, mut step, mut default, mut caps) = (0, 0, 0, 0, 0);
            let (mut value, mut flags) = (0, 0);
            // SAFETY: wskaźniki prowadzą do zmiennych lokalnych żyjących przez całe wywołanie.
            unsafe {
                if camera {
                    let c = self.camera.as_ref()?;
                    c.GetRange(id, &mut min, &mut max, &mut step, &mut default, &mut caps)
                        .ok()?;
                    c.Get(id, &mut value, &mut flags).ok()?;
                } else {
                    let c = self.image.as_ref()?;
                    c.GetRange(id, &mut min, &mut max, &mut step, &mut default, &mut caps)
                        .ok()?;
                    c.Get(id, &mut value, &mut flags).ok()?;
                }
            }
            let auto = if camera {
                CameraControl_Flags_Auto.0
            } else {
                VideoProcAmp_Flags_Auto.0
            };
            Some(Control {
                name: name.into(),
                value: value.into(),
                min: min.into(),
                max: max.into(),
                step: i64::from(step).max(1),
                default: default.into(),
                auto: (caps & auto != 0).then_some(flags & auto != 0),
            })
        }

        pub fn list(&self) -> Vec<Control> {
            table()
                .iter()
                .filter_map(|(n, id, c)| self.read(n, *id, *c))
                .collect()
        }

        pub fn set(&self, name: &str, s: Setting) -> Result<(), String> {
            let missing = || format!("kamera nie ma regulacji {name}");
            let (_, id, camera) = table()
                .into_iter()
                .find(|t| t.0 == name)
                .ok_or_else(missing)?;
            let c = self.read(name, id, camera).ok_or_else(missing)?;
            if s.auto && c.auto.is_none() {
                return Err(format!("{name}: kamera nie ma trybu automatycznego"));
            }
            let v = if s.auto { c.value } else { s.value };
            if !(c.min..=c.max).contains(&v) {
                return Err(format!("{name}: {}–{}", c.min, c.max));
            }
            // SAFETY: jak w `read`.
            let r = unsafe {
                if camera {
                    let f = if s.auto {
                        CameraControl_Flags_Auto
                    } else {
                        CameraControl_Flags_Manual
                    };
                    self.camera
                        .as_ref()
                        .ok_or_else(missing)?
                        .Set(id, v as i32, f.0)
                } else {
                    let f = if s.auto {
                        VideoProcAmp_Flags_Auto
                    } else {
                        VideoProcAmp_Flags_Manual
                    };
                    self.image
                        .as_ref()
                        .ok_or_else(missing)?
                        .Set(id, v as i32, f.0)
                }
            };
            r.map_err(|e| format!("{name}: {e}"))
        }
    }

    impl Drop for Controls {
        fn drop(&mut self) {
            // SAFETY: źródło należy do tego obiektu.
            unsafe {
                let _ = self.source.Shutdown();
            }
        }
    }
}
