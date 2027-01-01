fn main() -> anyhow::Result<()> {
    aurora::transaction::authorized_pacman(&std::env::args().skip(1).collect::<Vec<_>>())
}
