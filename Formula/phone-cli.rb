class PhoneCli < Formula
  desc "Unified zero-LLM-key CLI and MCP server for iPhone and Android"
  homepage "https://github.com/lusor-ai/phone-cli"
  version "0.4.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "7deec13828708ca0bbdf64bfef89ecb66d2a2ce7b9afdc9c623a3a9c59204d93"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "099fb30bd6ef77070e2b8cf901453ddd08c20a69360a68ffab9979f49b21c3e0"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_ARM64_SHA256"
    else
      url "https://github.com/lusor-ai/phone-cli/releases/download/v#{version}/phone-cli-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "c17eaa131cbbf05cbd4ffa4f261687eb90ff6064fab111608dbbbee9085f1793"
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
