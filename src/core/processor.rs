//! What games are told about the processor.

/// LLVM, which makes the code that draws for Mesa, knows what a processor can by its name. It uses
/// SVE on those of ARMv9, but many phones have it turned off, and their games would crash. There
/// they get the name of the last one without it, the Cortex-A78.
pub fn list(cpuinfo: &str) -> String {
    if cpuinfo.split_whitespace().any(|it| it == "sve") {
        return cpuinfo.into();
    }
    let is_newer = |it: &str| it.starts_with("CPU part") && (it.contains("0xd4") || it.contains("0xd8"));
    let lines = cpuinfo.lines().map(|it| if is_newer(it) { "CPU part\t: 0xd41" } else { it });
    lines.map(|it| format!("{it}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::list;

    const CORES: &str = "Features\t: fp asimd i8mm bf16\nCPU part\t: 0xd05\n\nCPU part\t: 0xd4e\n\nCPU part\t: 0xd82\n";

    #[test]
    fn hides_processors_without_their_sve() {
        let expected = "Features\t: fp asimd i8mm bf16\nCPU part\t: 0xd05\n\nCPU part\t: 0xd41\n\nCPU part\t: 0xd41\n";
        assert_eq!(list(CORES), expected);
    }

    #[test]
    fn keeps_processors_with_sve() {
        let cores = CORES.replace("bf16", "bf16 sve sve2");
        assert_eq!(list(&cores), cores);
    }
}
