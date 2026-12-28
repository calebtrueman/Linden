# Made by build.sh, which compiles the program first and says where everything is.
Name:           smooth-shell
Version:        %{smooth_version}
Release:        1%{?dist}
Summary:        A shell for KDE Plasma: bar, launcher, quick settings and desktop
License:        GPL-3.0-only
URL:            https://github.com/calebtrueman/Linden

Requires:       kwin >= 6
Requires:       plasma-workspace >= 6
Requires:       hicolor-icon-theme
Requires:       rsms-inter-fonts
# Copies and moves the files on the desktop.
Requires:       kde-cli-tools
# Writes the settings of the system: kwriteconfig6.
Requires:       kf6-kconfig
# The lock screen is shown by the locker of Plasma.
Requires:       kscreenlocker
# The login screen, for those who switch it on with smooth-login.
Suggests:       sddm sddm-wayland-plasma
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

Choose "Linden" instead of "Plasma" on the login screen, and it is the whole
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
install -Dm644 %{smooth_source}/packaging/fedora/xdg/kdeglobals -t %{buildroot}/usr/share/smooth/xdg
install -Dm644 %{smooth_source}/packaging/fedora/xdg/plasmashellrc -t %{buildroot}/usr/share/smooth/xdg
# The lock screen is a package for Plasma, the login screen a theme for SDDM. Both have the same face.
lock=%{buildroot}/usr/share/plasma/shells/io.github.fursonek.smooth
login=%{buildroot}/usr/share/sddm/themes/smooth
install -Dm644 %{smooth_source}/packaging/fedora/screens/lock/metadata.json -t $lock
install -Dm644 %{smooth_source}/packaging/fedora/screens/lock/{LockScreen.qml,Smooth.qml,PasswordSync.qml,qmldir} -t $lock/contents/lockscreen
install -Dm644 %{smooth_source}/packaging/fedora/screens/login/{Main.qml,metadata.desktop,theme.conf} -t $login
for d in $lock/contents/lockscreen $login; do
    install -m644 %{smooth_source}/packaging/fedora/screens/{Face,Button,Status}.qml %{smooth_words} %{smooth_source}/crates/compose/res/{icons,fraunces-medium}.ttf -t $d
done
install -Dm755 %{smooth_source}/packaging/fedora/smooth-login -t %{buildroot}/usr/bin
install -Dm644 %{smooth_source}/packaging/fedora/smooth-login-back.service -t %{buildroot}/usr/lib/systemd/system
install -Dm644 %{smooth_source}/packaging/fedora/smooth-login.conf -t %{buildroot}/usr/lib/tmpfiles.d
install -Dm755 %{smooth_frame} -t %{buildroot}%{_libdir}/qt6/plugins/org.kde.kdecoration3
install -Dm644 %{smooth_source}/LICENSE %{smooth_source}/crates/compose/res/fraunces-OFL.txt -t %{buildroot}/usr/share/licenses/smooth-shell
install -Dm644 %{smooth_source}/README.md -t %{buildroot}/usr/share/doc/smooth-shell
install -d %{buildroot}/usr/share/metainfo
sed 's/@VERSION@/%{version}/; s/@DATE@/%{smooth_date}/' %{smooth_source}/packaging/fedora/io.github.fursonek.smooth.metainfo.xml > %{buildroot}/usr/share/metainfo/io.github.fursonek.smooth.metainfo.xml

%preun
# When it is removed for good, everybody gets their panel and shortcuts back first.
if [ "$1" = 0 ]; then
    # Unlike the end of a session, this lets the shell of Plasma take over.
    pkill -INT -x smooth 2>/dev/null && sleep 2
    # And the login screen that was there before.
    /usr/bin/smooth-login off >/dev/null 2>&1
fi
exit 0

%files
%license /usr/share/licenses/smooth-shell/LICENSE
%license /usr/share/licenses/smooth-shell/fraunces-OFL.txt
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
/usr/share/plasma/shells/io.github.fursonek.smooth
%dir /usr/share/sddm
%dir /usr/share/sddm/themes
/usr/share/sddm/themes/smooth
/usr/lib/tmpfiles.d/smooth-login.conf
/usr/bin/smooth-login
/usr/lib/systemd/system/smooth-login-back.service
%{_libdir}/qt6/plugins/org.kde.kdecoration3/io.github.fursonek.smooth.frame.so
