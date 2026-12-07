# Third-party notices

No Mojang textures, logos, sounds or proprietary fonts are distributed here.
Game content is downloaded from official endpoints into user-local storage.

The Java helper depends on unmodified **MinecraftAuth 5.0.2**, LGPL-3.0-or-later:
https://github.com/RaphiMC/MinecraftAuth/tree/v5.0.2
Copyright (C) 2022–2026 RK_01/RaphiMC and contributors.
Users may replace its jar in the adjacent `lib` directory with a compatible build.
Its source and build instructions are available at that pinned upstream tag.

Other helper dependencies include Gson (Apache-2.0) and Lenni0451 Commons modules
(consult the exact Maven artifacts' license notices). Rust dependencies each retain
their own licenses. Before distributing binary packages, generate an inventory
from Cargo.lock and Gradle runtimeClasspath, include all required notices and
license texts, and preserve the LGPL replacement/source rights. CI artifacts are
development builds, not a substitute for a reviewed release license bundle.
