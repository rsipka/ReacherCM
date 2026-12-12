#!/usr/bin/env bash
# Signs .rpm packages in place with the repository key, so rpm and dnf can
# check them (gpgcheck=1, and `rpm -K` / `dnf install ./file.rpm` after the
# key is imported with `rpm --import`).
#
#   sign-rpm.sh <file.rpm>…
#
# The key comes from $REPO_GPG_PRIVATE_KEY (armored) and its passphrase from
# $REPO_GPG_PASSPHRASE, the same key that signs the apt and dnf indexes
# (package-repos.sh). It lives in a throwaway GNUPGHOME deleted on exit; the
# passphrase goes to gpg through a file inside it, never on a command line.
# Each package is then checked against the public key in a scratch rpm
# database, so a signature rpm cannot verify never reaches a release.
set -euo pipefail

[ $# -gt 0 ] || { echo "usage: sign-rpm.sh <file.rpm>…" >&2; exit 2; }
: "${REPO_GPG_PRIVATE_KEY:?the signing key is missing}"
: "${REPO_GPG_PASSPHRASE:?the signing key passphrase is missing}"

export GNUPGHOME
GNUPGHOME=$(mktemp -d)
trap 'gpgconf --kill gpg-agent >/dev/null 2>&1 || true; rm -rf "$GNUPGHOME"' EXIT
chmod 700 "$GNUPGHOME"
printf '%s\n' "$REPO_GPG_PRIVATE_KEY" | gpg --batch --quiet --import
fpr=$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr/ {print $10; exit}')
[ -n "$fpr" ] || { echo "No secret key was imported" >&2; exit 1; }

# A passphrase pasted into the secret from Windows or a web form can end in
# a carriage return or newline that is not part of it: drop those. Then
# prove the passphrase unlocks the key, so a wrong one says which secret to
# fix instead of a bare "Bad passphrase" from the signing tool.
REPO_GPG_PASSPHRASE=${REPO_GPG_PASSPHRASE%%[$'\r\n']*}
if ! printf 'check\n' | gpg --batch --yes --pinentry-mode loopback --passphrase-fd 3 --local-user "$fpr" \
	--clearsign --output /dev/null 3<<<"$REPO_GPG_PASSPHRASE" 2>/dev/null; then
	echo "::error::The secret APT_GPG_PASSPHRASE does not unlock the key in APT_GPG_PRIVATE_KEY ($fpr). Set it to that key's passphrase." >&2
	exit 1
fi

pass="$GNUPGHOME/passphrase"
(umask 077; printf '%s' "$REPO_GPG_PASSPHRASE" > "$pass")

# %__gpg defaults to gpg2 on some distributions (Ubuntu's rpm among them).
GPG_TTY=${GPG_TTY:-} rpmsign --addsign \
	--define "__gpg $(command -v gpg)" \
	--define "_gpg_name $fpr" \
	--define "_gpg_path $GNUPGHOME" \
	--define "_gpg_sign_cmd_extra_args --batch --pinentry-mode loopback --passphrase-file $pass" \
	"$@"

gpg --batch --armor --export "$fpr" > "$GNUPGHOME/public.asc"
mkdir "$GNUPGHOME/rpmdb"
rpmkeys --dbpath "$GNUPGHOME/rpmdb" --import "$GNUPGHOME/public.asc"
for f in "$@"; do
	out=$(rpmkeys --dbpath "$GNUPGHOME/rpmdb" --checksig -v "$f")
	echo "$out"
	# --checksig passes unsigned packages too (digests only): require a signature.
	grep -qiE 'signature.*: *OK' <<<"$out" || { echo "::error::$f has no valid signature" >&2; exit 1; }
done
echo "Signed with $fpr"
