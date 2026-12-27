//! A short local demo for the sign-in page. No networking or background autoplay.
use std::{cell::RefCell, io::Cursor};
use rodio::{OutputStream, Sink};
use crate::audio::decode::Decoded;
const DEMO: &[u8]=include_bytes!("../../../ui/sona/afterglow.mp3");
thread_local! {
    static SOUND: RefCell<Option<(Sink,OutputStream)>> = const { RefCell::new(None) };
}
pub fn toggle()->Result<bool,String>{
    SOUND.with(|cell|{
        let mut sound=cell.borrow_mut();
        if let Some((sink,_))=sound.as_ref(){
            if !sink.empty(){
                if sink.is_paused(){sink.play();}else{sink.pause();}
                return Ok(!sink.is_paused());
            }
        }
        let decoded=Decoded::open(Cursor::new(DEMO))?;
        let (output,handle)=OutputStream::try_default().map_err(|e|e.to_string())?;
        let sink=Sink::try_new(&handle).map_err(|e|e.to_string())?;
        sink.set_volume(0.35);
        sink.append(decoded);
        *sound=Some((sink,output));
        Ok(true)
    })
}
pub fn stop(){SOUND.with(|s|{s.borrow_mut().take();});}
pub fn ended()->bool{SOUND.with(|s|s.borrow().as_ref().is_none_or(|(sink,_)|sink.empty()))}
#[cfg(test)]
mod tests{
    #[test]fn embedded_audio_is_decodable(){
        let d=super::Decoded::open(super::Cursor::new(super::DEMO)).unwrap();
        assert!(d.take(48000).any(|s|s.abs()>0.0001));
    }
}
