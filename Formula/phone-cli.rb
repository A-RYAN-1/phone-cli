class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.7.1"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "d667e873d28d1f6851f7235d472cd03a19dd4dfaf8f13b435f77d6d080b2ee90"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "50043988eec614374af360be1c6b135b1e7765bab0d5e4f65f7e27a2ceeb4027"
    end
  end

  on_linux do
    depends_on arch: :x86_64
    url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "4befaeadda14d3c8a545a596778de49eb139286764b773b1176b66cc6905c357"
  end

  def install
    bin.install "phone"
    bin.install_symlink "phone" => "phone-cli"
  end

  test do
    assert_match "phone-cli #{version}", shell_output("#{bin}/phone --version")
  end
end
