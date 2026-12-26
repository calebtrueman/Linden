# Made by build.sh, which compiles the program first and says where everything is.
Name:           smooth-shell
Version:        %{smooth_version}
Release:        1%{?dist}
Summary:        A floating bar, launcher and quick settings for KDE Plasma
License:        GPL-3.0-only
URL:            https://github.com/fursonek/smooth

Requires:       kwin >= 6
Requires:       plasma-workspace >= 6
Requires:       hicolor-icon-theme
# For the screenshot button, the task manager, questions and file search.
Recommends:     spectacle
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

%install
install -Dm755 %{smooth_binary} %{buildroot}/usr/bin/smooth
install -Dm644 %{smooth_source}/crates/shell/res/linux/io.github.fursonek.smooth.desktop -t %{buildroot}/usr/share/applications
install -Dm644 %{smooth_source}/crates/shell/res/linux/smooth.svg %{buildroot}/usr/share/icons/hicolor/scalable/apps/io.github.fursonek.smooth.svg
install -Dm644 %{smooth_source}/packaging/fedora/smooth-tidy.desktop -t %{buildroot}/etc/xdg/autostart
install -Dm644 %{smooth_source}/LICENSE -t %{buildroot}/usr/share/licenses/smooth-shell
install -Dm644 %{smooth_source}/README.md -t %{buildroot}/usr/share/doc/smooth-shell
install -d %{buildroot}/usr/share/metainfo
sed 's/@VERSION@/%{version}/; s/@DATE@/%{smooth_date}/' %{smooth_source}/packaging/fedora/io.github.fursonek.smooth.metainfo.xml > %{buildroot}/usr/share/metainfo/io.github.fursonek.smooth.metainfo.xml

%preun
# When it is removed for good, everybody gets their panel and shortcuts back first.
if [ "$1" = 0 ]; then
    pkill -TERM -x smooth 2>/dev/null && sleep 2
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
