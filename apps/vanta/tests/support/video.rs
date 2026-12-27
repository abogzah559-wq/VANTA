//! Short videos of a moving checker, made through Windows' own H.264
//! encoder, for the tests that need a real file (`video_facts.rs`, the
//! lab VM's `desktop_vm.rs`).

use std::path::Path;

use windows::core::HSTRING;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFSTARTUP_LITE, MF_MT_AVG_BITRATE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Writes a short grey H.264 video through Windows' own encoder;
/// `hdr` marks it PQ in BT.2020 (HDR10's signal) as the file's colour
/// box ([`tag_pq`]: the encoder leaves the stream unmarked).
pub fn write_video(path: &Path, size: (u32, u32), rate: u32, frames: u32, hdr: bool) {
    // SAFETY: a sink writer this test owns, fed buffers it made.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        let writer =
            MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None).unwrap();
        let kind = |subtype| -> IMFMediaType {
            let t = MFCreateMediaType().unwrap();
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            t.SetGUID(&MF_MT_SUBTYPE, subtype).unwrap();
            t.SetUINT64(
                &MF_MT_FRAME_SIZE,
                (u64::from(size.0) << 32) | u64::from(size.1),
            )
            .unwrap();
            t.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(rate) << 32) | 1)
                .unwrap();
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .unwrap();
            t
        };
        let out = kind(&MFVideoFormat_H264);
        out.SetUINT32(&MF_MT_AVG_BITRATE, 800_000).unwrap();
        let stream = writer.AddStream(&out).unwrap();
        writer
            .SetInputMediaType(stream, &kind(&MFVideoFormat_NV12), None)
            .unwrap();
        writer.BeginWriting().unwrap();
        let bytes = size.0 * size.1 * 3 / 2;
        let duration = 10_000_000 / i64::from(rate);
        for i in 0..frames {
            let buffer = MFCreateMemoryBuffer(bytes).unwrap();
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None).unwrap();
            let luma = (size.0 * size.1) as usize;
            let all = std::slice::from_raw_parts_mut(data, bytes as usize);
            // A checker of 64-pixel squares moving 8 pixels a frame.
            for (y, line) in all[..luma].chunks_mut(size.0 as usize).enumerate() {
                for (x, px) in line.iter_mut().enumerate() {
                    let square = (x + i as usize * 8) / 64 + y / 64;
                    *px = if square.is_multiple_of(2) { 190 } else { 60 };
                }
            }
            all[luma..].fill(128);
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(bytes).unwrap();
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(&buffer).unwrap();
            sample.SetSampleTime(i64::from(i) * duration).unwrap();
            sample.SetSampleDuration(duration).unwrap();
            writer.WriteSample(stream, &sample).unwrap();
        }
        writer.Finalize().unwrap();
        let _ = MFShutdown();
    }
    if hdr {
        let mut file = std::fs::read(path).unwrap();
        tag_pq(&mut file);
        std::fs::write(path, file).unwrap();
    }
}

/// A box's size at `at`.
fn size_at(file: &[u8], at: usize) -> usize {
    u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize
}

/// Puts an `nclx` colour box saying PQ in BT.2020 (ISO/IEC 23001-8:
/// primaries 9, transfer 16, matrix 9) at the end of the video's
/// sample entry, as an HDR10 file carries it, and grows each box
/// around it. The file's index comes after its frames (Windows'
/// writer puts it there), so no frame moves.
fn tag_pq(file: &mut Vec<u8>) {
    let colr: [u8; 19] = [
        0, 0, 0, 19, b'c', b'o', b'l', b'r', b'n', b'c', b'l', b'x', 0, 9, 0, 16, 0, 9, 0,
    ];
    // Each box on the way and where its children start: past its
    // header, past stsd's count, past the sample entry's own fields.
    let path: [(&[u8; 4], usize); 7] = [
        (b"moov", 8),
        (b"trak", 8),
        (b"mdia", 8),
        (b"minf", 8),
        (b"stbl", 8),
        (b"stsd", 16),
        (b"avc1", 86),
    ];
    let mut starts = Vec::new();
    let (mut from, mut end) = (0, file.len());
    for (name, skip) in path {
        let mut at = from;
        loop {
            assert!(at + 8 <= end, "no {}", String::from_utf8_lossy(name));
            if &file[at + 4..at + 8] == name {
                break;
            }
            at += size_at(file, at);
        }
        starts.push(at);
        (from, end) = (at + skip, at + size_at(file, at));
    }
    assert!(
        file[..starts[0]].windows(4).any(|w| w == b"mdat"),
        "the index after the frames"
    );
    file.splice(end..end, colr);
    for at in starts {
        let grown = (size_at(file, at) + colr.len()) as u32;
        file[at..at + 4].copy_from_slice(&grown.to_be_bytes());
    }
}
