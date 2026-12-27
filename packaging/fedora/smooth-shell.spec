# Made by build.sh, which compiles the program first and says where everything is.
Name:           smooth-shell
Version:        %{smooth_version}
Release:        1%{?dist}
Summary:        A shell for KDE Plasma: bar, launcher, quick settings and desktop
License:        GPL-3.0-only
URL:            https://github.com/fursonek/smooth

Requires:       kwin >= 6
Requires:       plasma-workspace >= 6
Requires:       hicolor-icon-theme
# Copies and moves the files on the desktop.
Requires:       kde-cli-tools
# Writes the settings of the system: kwriteconfig6.
Requires:       kf6-kconfig
# Loaded when the program runs, so rpm does not find them itself. The second line is for painting with the graphics card.
Requires:       libwayland-client
Recommends:     libwayland-egl libglvnd-egl mesa-dri-drivers
# For the screenshot button, the task manager, questions and file search.
Recommends:     spectacle
# The pages for the system: screens and default apps, and a helper for new Bluetooth devices.
Recommends:     libkscreen xdg-utils bluedevil
# Reads the wallpapers of Fedora several times faster than we do.
Recommends:     libjxl
# About this PC, printers, and what fills the disk.
Recommends:     kinfocenter plasma-print-manager filelight
Recommends:     plasma-systemmonitor
Recommends:     kdialog
Recommends:     xdg-desktop-portal-kde
Recommends:     kf6-baloo-file
Recommends:     google-noto-color-emoji-fonts

# The program is optimised and stripped already.
%global debug_package %{nil}
%global __strip /bin/true

%description
Smooth takes the place of the panel, the application launcher, Alt+Tab and the
quick settings of KDE Plasma. It is a floating bar of glass islands, with one
pill in the middle that grows into whatever you need. The panel comes back as
soon as Smooth ends, whatever the reason.

Choose "Smooth" instead of "Plasma" on the login screen, and it is the whole
shell: with the wallpaper, the icons on the desktop and the notifications.

%install
install -Dm755 %{smooth_binary} %{buildroot}/usr/bin/smooth
install -Dm644 %{smooth_source}/crates/shell/res/linux/io.github.fursonek.smooth.desktop -t %{buildroot}/usr/share/applications
install -Dm644 %{smooth_source}/crates/shell/res/linux/smooth.svg %{buildroot}/usr/share/icons/hicolor/scalable/apps/io.github.fursonek.smooth.svg
install -Dm644 %{smooth_source}/packaging/fedora/smooth-tidy.desktop -t %{buildroot}/etc/xdg/autostart
install -Dm755 %{smooth_source}/packaging/fedora/smooth-session -t %{buildroot}/usr/libexec
install -Dm644 %{smooth_source}/packaging/fedora/smooth-fallback.service -t %{buildroot}/usr/lib/systemd/user
install -Dm644 %{smooth_source}/packaging/fedora/smooth.desktop -t %{buildroot}/usr/share/wayland-sessions
install -Dm644 %{smooth_source}/packaging/fedora/xdg/kded5rc -t %{buildroot}/usr/share/smooth/xdg
install -Dm755 %{smooth_frame} -t %{buildroot}%{_libdir}/qt6/plugins/org.kde.kdecoration3
install -Dm644 %{smooth_source}/LICENSE -t %{buildroot}/usr/share/licenses/smooth-shell
install -Dm644 %{smooth_source}/README.md -t %{buildroot}/usr/share/doc/smooth-shell
install -d %{buildroot}/usr/share/metainfo
sed 's/@VERSION@/%{version}/; s/@DATE@/%{smooth_date}/' %{smooth_source}/packaging/fedora/io.github.fursonek.smooth.metainfo.xml > %{buildroot}/usr/share/metainfo/io.github.fursonek.smooth.metainfo.xml

%preun
# When it is removed for good, everybody gets their panel and shortcuts back first.
if [ "$1" = 0 ]; then
    # Unlike the end of a session, this lets the shell of Plasma take over.
    pkill -INT -x smooth 2>/dev/null && sleep 2
fi
exit 0

%files
%license /usr/share/licenses/smooth-shell/LICENSE
%doc /usr/share/doc/smooth-shell/README.md
/usr/bin/smooth
/usr/share/applications/io.github.fursonek.smooth.desktop
/usr/share/icons/hicolor/scalable/apps/io.github.fursonek.smooth.svg
/usr/share/metainfo/io.github.fursonek.smooth.metainfo.xml
/etc/xdg/autostart/smooth-tidy.desktop
/usr/libexec/smooth-session
/usr/lib/systemd/user/smooth-fallback.service
/usr/share/wayland-sessions/smooth.desktop
/usr/share/smooth
%{_libdir}/qt6/plugins/org.kde.kdecoration3/io.github.fursonek.smooth.frame.so
