//! Gegenstück zu `Kern.kt`: reicht den Context an die Prüfung der Zertifikate weiter
use jni::{
    EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    objects::{JClass, JObject},
};

#[unsafe(no_mangle)]
pub extern "system" fn Java_at_ittrail_werkbank_kern_Kern_start<'a>(mut env: EnvUnowned<'a>, _class: JClass<'a>, context: JObject<'a>) {
    env.with_env(|env| leitung::init_android(env, context)).resolve::<ThrowRuntimeExAndDefault>();
}
