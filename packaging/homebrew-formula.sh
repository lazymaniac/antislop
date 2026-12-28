#!/bin/sh
# Prints the Homebrew formula for a published release, for the tap
# lazymaniac/homebrew-tap (Formula/antislop.rb):
#   packaging/homebrew-formula.sh v0.2.0 > ../homebrew-tap/Formula/antislop.rb
# ANTISLOP_REPO=OWNER/NAME takes the release of another repository, such as a
# fork; without it that is lazymaniac/antislop.
set -eu
tag=${1:?usage: homebrew-formula.sh TAG}
repo=${ANTISLOP_REPO:-lazymaniac/antislop}
url="https://github.com/$repo/releases/download/$tag"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
gh release download "$tag" --repo "$repo" --pattern '*.sha256' --dir "$dir"
sum() {
    file="$dir/antislop-$tag-$1.tar.gz.sha256"
    checksum=$(cut -d' ' -f1 "$file" 2>/dev/null || true)
    if [ -z "$checksum" ]; then
        echo "release $tag of $repo has no checksum for $1" >&2
        return 1
    fi
    echo "$checksum"
}
# Before the text: a failed command inside it would not stop the script.
mac_arm=$(sum aarch64-apple-darwin)
mac_intel=$(sum x86_64-apple-darwin)
linux_arm=$(sum aarch64-unknown-linux-gnu)
linux_intel=$(sum x86_64-unknown-linux-gnu)
cat <<EOF
class Antislop < Formula
  desc "Local team of AI agents working through the CLIs you already use"
  homepage "https://github.com/$repo"
  version "${tag#v}"
  license "MIT"

  on_macos do
    on_arm do
      url "$url/antislop-$tag-aarch64-apple-darwin.tar.gz"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$url/antislop-$tag-x86_64-apple-darwin.tar.gz"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$url/antislop-$tag-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$url/antislop-$tag-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install "antislop"
    pkgshare.install "examples"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/antislop --version")
  end
end
EOF
