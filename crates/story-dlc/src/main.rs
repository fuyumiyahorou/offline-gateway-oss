fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    anyhow::ensure!(args.len() == 2, "usage: story-dlc IR_DIRECTORY OUTPUT_ROOT");
    println!(
        "{}",
        story_dlc::compile(args[0].as_ref(), args[1].as_ref())?.display()
    );
    Ok(())
}
