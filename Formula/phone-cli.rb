class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.7.4"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "dc67479bccc8b9c007fb1204f4ac988bd5452b8781ca2f96f1264ec4ed859eac"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "9d153d8361985feeb6c05c1201afae86eb1fb6ff3da39b7a4d130d912f550724"
    end
  end

  on_linux do
    depends_on arch: :x86_64
    url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "807cd69b57fff06ab8b8e5f3605efe6da3a9f0e8ee36037ca2f2d9ae988f9f2e"
  end

  def install
    bin.install "phone"
    bin.install_symlink "phone" => "phone-cli"
    (bin/"android-engine").install "android-engine/classes.dex" if File.file?("android-engine/classes.dex")
  end

  test do
    assert_match "phone-cli #{version}", shell_output("#{bin}/phone --version")
  end
end
