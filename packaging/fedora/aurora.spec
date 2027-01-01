%global debug_package %{nil}
%global _build_id_links none
Name: aurora-maintenance-core
Version: %{_aurora_version}
Release: %{_aurora_revision}%{?dist}
Summary: Aurora command-line tools and user service
License: LicenseRef-Undeclared
BuildArch: %{_aurora_arch}

%description
Aurora command-line tools and per-user maintenance service.

%package -n aurora-maintenance-gui
Summary: Aurora GTK desktop application
Requires: aurora-maintenance-core = %{version}-%{release}

%description -n aurora-maintenance-gui
Aurora GTK desktop application and desktop integration.

%prep
%build
%install
mkdir -p %{buildroot}
cp -a %{_aurora_stage}/core/. %{buildroot}/
cp -a %{_aurora_stage}/gui/. %{buildroot}/

%files
/usr/bin/aurora
/usr/bin/aurorad
/usr/lib/systemd/user/aurorad.service

%files -n aurora-maintenance-gui
/usr/bin/aurora-gtk
/usr/share/applications/io.github.chikobara.Aurora.Desktop.desktop
/usr/share/icons/hicolor/scalable/apps/io.github.chikobara.Aurora.Desktop.svg
