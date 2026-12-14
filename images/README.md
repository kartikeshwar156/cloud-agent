# Base images

The host agent boots every VM from a copy of one base rootfs (`CA_BASE_ROOTFS`) plus a kernel
(`CA_KERNEL`). Today that is the Ubuntu 24.04 rootfs and kernel from the Firecracker CI, built with
the steps in `Notes/Scripts/rootFsAndKernel.txt`.

Next steps:

1. **Runtime images.** One rootfs per runtime with the language preinstalled, for example
   `node22.ext4` and `python312.ext4`. Build them by mounting a copy of the base image and
   installing packages through `chroot`. The analyzer's `runtime` field then picks the image.
2. **OCI → ext4.** Build the app with Railpack/Nixpacks/Buildpacks into an OCI image, export its
   filesystem, and turn it into ext4 with `mkfs.ext4 -d`. Do the build inside a throwaway microVM.
3. **Smaller and faster.** Strip docs and locales, use a minimal init instead of full systemd for
   simple apps, and share a read-only base disk with a small writable overlay per VM.
4. **Snapshots.** Boot each runtime image once, snapshot it, and restore new VMs from the snapshot
   for starts measured in milliseconds.
