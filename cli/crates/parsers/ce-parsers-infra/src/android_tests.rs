use super::*;

fn parse_android(path: &str, src: &str) -> ParsedFile {
    let ctx = ParseContext::new(path, src).with_project("android-app", "ws:p:android-app:");
    AndroidParser.parse(&ctx).expect("android parse")
}

#[test]
fn extracts_components_launcher_deeplinks_intent_actions_and_permissions() {
    let src = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
package="com.example.shop">
<uses-permission android:name="android.permission.INTERNET" />

<application android:label="Shop">
    <activity android:name=".MainActivity" android:exported="true">
        <intent-filter>
            <action android:name="android.intent.action.MAIN" />
            <category android:name="android.intent.category.LAUNCHER" />
        </intent-filter>
        <intent-filter>
            <action android:name="android.intent.action.VIEW" />
            <category android:name="android.intent.category.DEFAULT" />
            <data android:scheme="https" android:host="shop.example.com" android:pathPrefix="/orders" />
        </intent-filter>
    </activity>

    <service android:name=".SyncService" android:exported="false" />

    <receiver android:name=".BootReceiver" android:exported="true">
        <intent-filter>
            <action android:name="android.intent.action.BOOT_COMPLETED" />
        </intent-filter>
    </receiver>

    <provider android:name=".OrderProvider" android:authorities="com.example.shop.orders" />
</application>
</manifest>
"#;
    let pf = parse_android("app/src/main/AndroidManifest.xml", src);

    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::EntryPoint
            && n.name == "com.example.shop.MainActivity"
            && n.prop("is_launcher") == Some(&json!(true))
            && n.prop("exported") == Some(&json!(true))
    }));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::EntryPoint && n.name == "com.example.shop.SyncService"));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::EntryPoint && n.name == "com.example.shop.BootReceiver"));
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::EntryPoint
            && n.name == "com.example.shop.OrderProvider"
            && n.prop("authorities") == Some(&json!("com.example.shop.orders"))
    }));
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint && n.name == "VIEW https://shop.example.com/orders"
    }));
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint && n.name == "INTENT android.intent.action.BOOT_COMPLETED"
    }));
    assert!(pf
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Policy && n.name == "android.permission.INTERNET"));
}
