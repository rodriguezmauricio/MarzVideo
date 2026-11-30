//! `marz-parts join <folder.marz>`: adopt the folder's `parts/N.marz` takes and make the joined copies
//! (what the app does when it opens a project). Used by `pnpm sample:parts` and for checks.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some("join"), Some(dir)) = (args.first().map(String::as_str), args.get(1)) else {
        eprintln!("usage: marz-parts join <folder.marz>");
        std::process::exit(2);
    };
    let tools = marz_capture::ffmpeg::find_ffmpeg().and_then(|f| Ok((f, marz_capture::ffmpeg::find_ffprobe()?)));
    let Ok((ffmpeg, ffprobe)) = tools else {
        eprintln!("ffmpeg or ffprobe was not found");
        std::process::exit(1);
    };
    match marz_capture::parts::prepare(std::path::Path::new(dir), &ffmpeg, &ffprobe) {
        Ok(p) => println!("parts: {}, newest part from {:?} us", p.has_parts, p.new_part_us),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
