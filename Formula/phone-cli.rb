class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.6.1"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "5739f6e191cc9860d1dc13dbc2961ea24f32c63b659705663ee646b3a5ff2680"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "50c374c8e62dc1a82b1174c667cde67f17633c8efb2d02d14ca7aa492afa59a9"
    end
  end

  on_linux do
    depends_on arch: :x86_64
    url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "01c89054131ef9d15ad3fe36e5cd60212890454af26d48f1e01170c75a6b0dc7"
  end

  def install
    bin.install "phone"
    bin.install_symlink "phone" => "phone-cli"
  end

  test do
    assert_match "phone-cli #{version}", shell_output("#{bin}/phone --version")
  end
end
