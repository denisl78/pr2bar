# The dnf and apt repository

Every `v*` tag can also publish the packages to `https://denisl78.github.io/pr2bar/`, where `dnf` and `apt` find updates.
Ubuntu 22.04 has its own packages, in `deb-ubuntu22.04` instead of `deb`.
The `linux-repo` job in `.github/workflows/build.yml` does it, with `packaging/make-repo.sh`. It is off until these steps
are done, once. They need the `gh` command, logged in.

1. Turn on Pages, published by GitHub Actions, and let `v*` tags publish as well as `master`:

       R=denisl78/pr2bar
       gh api -X POST repos/$R/pages -f build_type=workflow
       gh api -X PUT repos/$R/environments/github-pages --input - <<< \
         '{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}'
       gh api -X POST repos/$R/environments/github-pages/deployment-branch-policies -f name='v*' -f type=tag
       gh api -X POST repos/$R/environments/github-pages/deployment-branch-policies -f name=master -f type=branch

   If the last one says that it already exists, that is fine.

2. Make the signing key, and store it where only that job can read it:

       export GNUPGHOME=$(mktemp -d)
       gpg --batch --passphrase '' --quick-generate-key 'pr2bar packages' rsa4096 sign never
       (umask 077; gpg --armor --export-secret-keys > ~/pr2bar-signing-key.asc)
       gh secret set PACKAGE_SIGNING_KEY --env github-pages -R $R < ~/pr2bar-signing-key.asc
       unset GNUPGHOME

   Move `~/pr2bar-signing-key.asc` to a password manager and delete the file. Whoever has it can sign packages that your
   users' computers trust. If it is lost, every user has to trust a new key.

3. Turn the job on, and publish the releases that are already there:

       gh variable set PACKAGE_REPOSITORY --body on -R $R
       gh workflow run build.yml --ref master -R $R

To turn it off again: `gh variable set PACKAGE_REPOSITORY --body off -R denisl78/pr2bar`. What is published stays.
