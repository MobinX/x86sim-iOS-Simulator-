//! Apple's image networks a retail firmware has only for the Neural Engine: what a network computes with elsewhere, its
//! `.espresso.weights` or `.espresso.weights_nonane` ("no ANE"), is left out where its compiled form (`.hwx`) is there, and
//! nothing here runs that. Vision's image classification, saliency, feature prints, accurate text recognition, face
//! landmarks and others then answer with an error. An iOS simulator's runtime, for Macs, has most of them whole: the
//! missing files are copied from one the user has installed (never committed or shipped), once for all devices of the
//! firmware.
use anyhow::Result;
use std::path::{Path, PathBuf};

/// Where such networks are that a simulator's runtime has whole (iOS 27.2: 21, 160 MB)
const FRAMEWORKS: [&str; 5] = [
    "System/Library/Frameworks/Vision.framework",
    "System/Library/PrivateFrameworks/CoreSceneUnderstanding.framework",
    "System/Library/PrivateFrameworks/SensitiveContentAnalysisML.framework",
    "System/Library/PrivateFrameworks/TextRecognition.framework",
    "System/Library/PrivateFrameworks/VisionCore.framework",
];
const WEIGHTS: [&str; 2] = ["weights", "weights_nonane"];

/// The networks (their paths without `.espresso.net`) below `dir`, by their paths in `root`
fn networks(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
        let name = e.file_name();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            networks(root, &dir.join(name), out);
        } else if let Some(n) = name.to_str().and_then(|n| n.strip_suffix(".espresso.net")) {
            out.push(dir.join(n));
        }
    }
}

/// Copies the missing weights into `firmware` from the first of `runtimes` that has the network: with the same shapes, it
/// is the same one. Its description (`.espresso.net`), which may state the weights another way, comes along. How many
/// networks were copied, and the names of those still without weights.
pub fn ensure(firmware: &Path, runtimes: &[PathBuf]) -> Result<(usize, Vec<String>)> {
    let part = |root: &Path, n: &Path, ext: &str| root.join(format!("{}.espresso.{ext}", n.display()));
    let weights = |root: &Path, n: &Path| WEIGHTS.into_iter().find(|w| part(root, n, w).exists());
    let mut all = Vec::new();
    FRAMEWORKS.iter().for_each(|f| networks(firmware, Path::new(f), &mut all));
    let (mut copied, mut missing) = (0, Vec::new());
    for n in all.iter().filter(|n| weights(firmware, n).is_none()) {
        let shape = std::fs::read(part(firmware, n, "shape")).ok();
        let same = |r: &&PathBuf| shape.is_some() && std::fs::read(part(r, n, "shape")).ok() == shape;
        let Some((from, w)) = runtimes.iter().filter(same).find_map(|r| Some((r, weights(r, n)?))) else {
            missing.extend(n.file_name().map(|f| f.to_string_lossy().into_owned()));
            continue;
        };
        // (the weights last: they say that it is done. By a rename: the firmware's files can be links that others share)
        for ext in ["net", w] {
            let (to, new) = (part(firmware, n, ext), part(firmware, n, &format!("{ext}.{}", std::process::id())));
            std::fs::copy(part(from, n, ext), &new).and_then(|_| std::fs::rename(&new, &to)).inspect_err(|_| drop(std::fs::remove_file(&new)))?;
        }
        copied += 1;
    }
    missing.sort();
    Ok((copied, missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_gets_its_weights_from_a_runtime_with_the_same_shapes() {
        let t = crate::dev::testutil::tmp("retail-models");
        let at = |root: &str, n: &str, ext: &str| t.join(root).join(FRAMEWORKS[0]).join("m").join(format!("{n}.espresso.{ext}"));
        let put = |root: &str, n: &str, ext: &str, what: &str| {
            std::fs::create_dir_all(at(root, n, ext).parent().unwrap()).unwrap();
            std::fs::write(at(root, n, ext), what).unwrap();
        };
        for (n, shape) in [("a", "1x2"), ("b", "3x4"), ("c", "5x6"), ("d", "7x8")] {
            put("fw", n, "net", "fw");
            put("fw", n, "shape", shape);
        }
        put("fw", "c", "weights", "its own");
        let fw = t.join("fw");
        assert_eq!(ensure(&fw, &[]).unwrap(), (0, ["a", "b", "d"].map(String::from).to_vec()), "no runtime is installed");
        for (root, n, shape, w) in [("old", "a", "9x9", "weights"), ("new", "a", "1x2", "weights"), ("new", "c", "5x6", "weights"), ("new", "d", "7x8", "weights_nonane")] {
            put(root, n, "net", root);
            put(root, n, "shape", shape);
            put(root, n, w, root);
        }
        let runtimes = ["old", "new", "gone"].map(|r| t.join(r));
        assert_eq!(ensure(&fw, &runtimes).unwrap(), (2, vec!["b".to_string()]));
        let read = |n: &str, ext: &str| std::fs::read_to_string(at("fw", n, ext)).ok();
        assert_eq!((read("a", "net"), read("a", "weights")), (Some("new".into()), Some("new".into())), "the one with its shapes");
        assert_eq!((read("d", "weights"), read("d", "weights_nonane")), (None, Some("new".into())), "under the name the runtime has");
        assert_eq!((read("c", "net"), read("c", "weights")), (Some("fw".into()), Some("its own".into())), "whole already");
        assert_eq!(ensure(&fw, &runtimes).unwrap(), (0, vec!["b".to_string()]), "once");
        std::fs::remove_dir_all(t).unwrap();
    }
}
