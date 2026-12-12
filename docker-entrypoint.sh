#!/bin/sh
set -eu

pom_bin=${POM_BIN:-/usr/local/bin/pom}
plugin_host=${POM_PLUGIN_HOST:-/usr/local/bin/pom-plugin-host}

if [ ! -x "$pom_bin" ]; then
    echo "pom não encontrado ou não executável: $pom_bin" >&2
    exit 127
fi
if [ ! -x "$plugin_host" ]; then
    echo "pom-plugin-host não encontrado ou não executável: $plugin_host" >&2
    exit 127
fi

# CUDA forward compatibility: /usr/local/cuda/compat holds the driver library
# of the image's toolkit, for a host whose kernel driver is older. It works only
# while it is newer than the kernel driver; an older one (the host's driver was
# updated past the image's toolkit) makes every CUDA program fail with "system
# has unsupported display driver / cuda driver combination" (error 803). So the
# folder stays on the path only when its driver is newer than the kernel's.
compat_dir=${POM_CUDA_COMPAT_DIR:-/usr/local/cuda/compat}
kernel_driver_file=${POM_NVIDIA_VERSION_FILE:-/proc/driver/nvidia/version}
compat_driver=$(ls "$compat_dir" 2>/dev/null | sed -n 's/^libcuda\.so\.\([0-9]*\.[0-9.]*\)$/\1/p' | sort -V | tail -n 1)
kernel_driver=$(head -n 1 "$kernel_driver_file" 2>/dev/null | grep -oE '[0-9]+\.[0-9]+(\.[0-9]+)?' | head -n 1)
if [ -n "${LD_LIBRARY_PATH-}" ] && [ -n "$compat_driver" ] && [ -n "$kernel_driver" ]; then
    newest=$(printf '%s\n%s\n' "$compat_driver" "$kernel_driver" | sort -V | tail -n 1)
    if [ "$newest" = "$kernel_driver" ]; then
        LD_LIBRARY_PATH=$(printf '%s' "$LD_LIBRARY_PATH" | tr ':' '\n' | grep -vx "$compat_dir" | paste -sd: -)
        export LD_LIBRARY_PATH
    fi
fi

# The host needs the Enterprise artifact downloaded after activation. That is why
# pom starts it as a child, passing the plugin path and connecting stdin/stdout
# to the IPC frames. A host started empty at boot would have no plugin to load
# and would not be the process pom uses.
export POM_PLUGIN_HOST="$plugin_host"
exec "$pom_bin" "$@"
