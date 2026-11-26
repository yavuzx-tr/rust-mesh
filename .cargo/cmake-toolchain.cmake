# Used only by bundled C dependencies built through the `cmake` crate (libopus).
# Fedora/RHEL's GNUInstallDirs defaults to lib64, but audiopus_sys links from lib/.
set(CMAKE_INSTALL_LIBDIR lib CACHE PATH "Library install dir" FORCE)
