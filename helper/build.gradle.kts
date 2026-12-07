plugins { application }
repositories { mavenCentral(); maven("https://maven.lenni0451.net/releases") }
dependencies { implementation("net.raphimc:MinecraftAuth:5.0.2") }
java { toolchain { languageVersion.set(JavaLanguageVersion.of(17)) } }
application { mainClass.set("dev.hearth.AuthHelper") }
tasks.jar {
    archiveFileName.set("auth-helper.jar")
    manifest { attributes["Main-Class"] = "dev.hearth.AuthHelper"; attributes["Class-Path"] = configurations.runtimeClasspath.get().files.joinToString(" ") { "lib/${it.name}" } }
}
tasks.register<Copy>("bundle") { dependsOn(tasks.jar); from(tasks.jar); into(layout.buildDirectory.dir("bundle")); into("lib") { from(configurations.runtimeClasspath) } }
tasks.named("installDist") { dependsOn("bundle") }
