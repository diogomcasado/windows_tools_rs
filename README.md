# Windows Tools RS


<p align="center">
  <a href="https://github.com/diogomcasado/windows_tools_rs/releases/latest">
    <img alt="Latest version" src="https://img.shields.io/github/v/release/diogomcasado/windows_tools_rs?label=download&labelColor=232326&color=ff6a1a">
  </a>
  <a href="https://www.codefactor.io/repository/github/diogomcasado/windows_tools_rs">
    <img alt="CodeFactor" src="https://www.codefactor.io/repository/github/diogomcasado/windows_tools_rs/badge">
  </a>
  <img alt="Latest commit" src="https://img.shields.io/github/last-commit/diogomcasado/windows_tools_rs">
  <img alt="Downloads" src="https://img.shields.io/github/downloads/diogomcasado/windows_tools_rs/total">
  <a href="https://github.com/diogomcasado/windows_tools_rs/network/updates">
  <img src="https://shieldcn.dev/github/dependabot/diogomcasado/windows_tools_rs.svg" alt="Dependabot">
  </a>
</p>


An updated version of [windows_tools](https://github.com/diogomcasado/windows_tools) a tool for Windows 10 and 11 that runs the built-in repair, cleanup and network commands with one click and shows their output live. Written in Rust with [egui](https://github.com/emilk/egui).

![Windows Tools](docs/screenshot.png)

## Features

- Repair system files (SFC), check the disk (CHKDSK) and clear temporary files
- Switch DNS to Cloudflare, Google or Quad9, or back to automatic
- Flush DNS and reset the network
- Turn Windows Update and telemetry on or off
- Remove the Windows product key
- See your system details: Windows version, hardware, firewall, TPM and DNS

## Usage

Run `windows_tools.exe`. It asks for administrator rights, which most of the tools need.

## Build

With [Rust](https://rustup.rs) installed, run this in the project folder:

```
cargo build --release
```

The program is then in `target\release\windows_tools.exe`.

To run it without administrator rights while developing, in PowerShell:

```powershell
$env:WINDOWS_TOOLS_NO_UAC=1; cargo run
```

## License

[GPL-3.0](https://www.gnu.org/licenses/gpl-3.0.html). Provided without warranty.

Made for educational purposes only.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
