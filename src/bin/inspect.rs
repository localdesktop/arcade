//! For developers: what the app finds in a program or a shortcut. `inspect FILE [ICON.ico]`

use localarcade::core::{pe, shortcut};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let file = args.next().unwrap_or_default();
    let data = std::fs::read(&file)?;
    println!("{:?} {:?} {:?}", pe::product(&data), pe::kind(file.rsplit('/').next().unwrap_or_default(), &data), shortcut::read(&data));
    if let (Some(icon), Some(to)) = (pe::icon(&data), args.next()) {
        println!("icon of {} bytes, {}x{}", icon.len(), icon[6], icon[7]);
        std::fs::write(to, icon)?;
    }
    Ok(())
}
