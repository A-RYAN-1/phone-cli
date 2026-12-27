class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.6.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "4c811ad90a923b97b65a25e1910e9000649b87444029ed6721f6edae716e28d9"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "c99047291e01fa4f0610359d167ba6e9ef4e24f36fb72bdfbfb68d110cbd30e3"
    end
  end

  on_linux do
    depends_on arch: :x86_64
    url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "36f3a45d48b2314cde063fb664c96cb2165365343250da6f2f9390d8eb40f8b3"
  end

  def install
    bin.install "phone"
    bin.install_symlink "phone" => "phone-cli"
  end

  test do
    assert_match "phone-cli #{version}", shell_output("#{bin}/phone --version")
  end
end
