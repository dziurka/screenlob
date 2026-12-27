// SPDX-License-Identifier: GPL-3.0-only
// Names for our widgets. GNOME keeps every type until the next login, also the ones
// of a build that has been replaced, so the name of the build is part of them.

import Gio from 'gi://Gio';

const build = Gio.File.new_for_uri(import.meta.url).get_parent().get_parent().get_basename();

export const typeName = name => `Screenlob-${build}-${name}`.replaceAll('.', '_');
