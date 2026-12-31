//! Offline Mandarin only. Never fall through to cloud or the user's default foreign voice.
use windows::{
    Win32::{Media::Speech::*, System::Com::*},
    core::{PCWSTR, w},
};

pub(super) fn mandarin() -> windows::core::Result<ISpVoice> {
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        category.SetId(SPCAT_VOICES, false)?;
        let token = category
            .EnumTokens(w!("Language=804"), PCWSTR::null())?
            .Item(0)?;
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.SetVoice(&token)?;
        voice.SetRate(6)?;
        Ok(voice)
    }
}

#[cfg(test)]
pub(super) fn redirect(
    voice: &ISpVoice,
    path: &std::path::Path,
) -> windows::core::Result<ISpStream> {
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    unsafe {
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        let pcm = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 1,
            nSamplesPerSec: 22050,
            nAvgBytesPerSec: 44100,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let wave = windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
        stream.BindToFile(
            &windows::core::HSTRING::from(path.as_os_str()),
            SPFM_CREATE_ALWAYS,
            Some(&wave),
            Some(&pcm),
            0,
        )?;
        voice.SetOutput(&stream, false)?;
        Ok(stream)
    }
}
