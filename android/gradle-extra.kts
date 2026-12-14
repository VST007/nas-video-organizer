
// --- Video Organizer: SMB library for NasPlugin.kt (appended by CI) ---
dependencies {
    implementation("eu.agno3.jcifs:jcifs-ng:2.1.9")
}
android {
    packaging {
        resources {
            excludes += setOf("META-INF/versions/9/OSGI-INF/MANIFEST.MF", "META-INF/DEPENDENCIES", "META-INF/INDEX.LIST")
        }
    }
}
