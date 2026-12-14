//! The speakers' volume, for the bar's volume icon and the island's volume display (AudioVolume.cs's master
//! level): read, set and mute on the default output. `forget` lets go of the device after the default output
//! moved, so the next read follows it.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

#[derive(Default)]
pub struct Volume { ep: Option<IAudioEndpointVolume> }

impl Volume {
    pub fn new() -> Volume { Volume { ep: None } }

    fn ep(&mut self) -> Option<&IAudioEndpointVolume> {
        if self.ep.is_none() {
            // SAFETY: plain COM creation and activation with no pointers of ours; each step hands back an owned reference (an error if COM isn't set up on this thread), and only the endpoint volume is kept.
            self.ep = unsafe {
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .and_then(|e| e.GetDefaultAudioEndpoint(eRender, eMultimedia))
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
                    .ok()
            };
        }
        self.ep.as_ref()
    }

    /// The level in percent (-1 with no output) and whether it's muted.
    pub fn get(&mut self) -> (i32, bool) {
        let Some(ep) = self.ep() else { return (-1, false) };
        // SAFETY: `ep` is the endpoint volume this Volume holds, alive for the call.
        unsafe {
            match ep.GetMasterVolumeLevelScalar() {
                Ok(l) => ((l * 100.0).round() as i32, ep.GetMute().map(|b| b.as_bool()).unwrap_or(false)),
                Err(_) => { self.ep = None; (-1, false) }
            }
        }
    }

    /// Set the level (0..100); turning it up unmutes, as Windows' own slider does.
    pub fn set(&mut self, v: i32) {
        let v = v.clamp(0, 100);
        if let Some(ep) = self.ep() {
            // SAFETY: `ep` is the endpoint volume this Volume holds; the event-context GUID is optional and passed as null.
            unsafe {
                let _ = ep.SetMasterVolumeLevelScalar(v as f32 / 100.0, std::ptr::null());
                if v > 0 { let _ = ep.SetMute(false, std::ptr::null()); }
            }
        }
    }

    pub fn forget(&mut self) { self.ep = None; }
}
