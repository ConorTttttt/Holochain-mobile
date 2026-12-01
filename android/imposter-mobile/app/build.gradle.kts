plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

providers.gradleProperty("imposterBuildDir").orNull?.let {
    layout.buildDirectory.set(file(it))
}

android {
    namespace = "dev.holochain.imposter.mobile"
    compileSdk = 35
    buildToolsVersion = "35.0.0"
    ndkVersion = "27.2.12479018"
    defaultConfig {
        applicationId = "dev.holochain.imposter.mobile"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0-probe"
        ndk {
            abiFilters += (project.findProperty("androidAbis") as String? ?: "x86_64").split(",")
        }
    }
    val staging = providers.gradleProperty("imposterStaging").orNull
        ?: error("Build with scripts/build-imposter-apk.sh")
    sourceSets.named("main") {
        assets.srcDir("$staging/assets")
        jniLibs.srcDir("$staging/jniLibs")
    }
    packaging.jniLibs.useLegacyPackaging = false
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}
