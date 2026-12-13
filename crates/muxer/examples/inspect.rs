use std::path::PathBuf;
fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let p = PathBuf::from(args.next().expect("Input recording"));
    println!("original {:?}", qr_muxer::index(&p)?);
    if let Some(dest) = args.next() {
        let out = PathBuf::from(dest);
        qr_muxer::recover(&p, &out)?;
        println!(
            "conventional MP4: {} / {:?}",
            qr_muxer::finalize(&out)?,
            qr_muxer::index(&out)?
        );
    }
    Ok(())
}
