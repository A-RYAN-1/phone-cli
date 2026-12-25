class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.1.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "0eb253d138694e7e2b6f38ccaeaf07811233d44521e1ef0a69fb5230aa429570"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "c3c2d2c107fab7479b74b7f29527aaee5c9eada7c3466bc6915a111d3b733aba"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "062701dcc43c470891312355f07429818887fb99850ded638dd71b6fa924934d"
    end
  end

  def install
    bin.install "phone"
    bin.install_symlink "phone" => "phone-cli"
  end

  test do
    assert_match "phone-cli #{version}", shell_output("#{bin}/phone --version")
  end
end
