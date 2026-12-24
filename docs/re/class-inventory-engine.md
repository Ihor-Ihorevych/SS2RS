# Classes of the engine and tool modules that the data uses (T01-218)

- **Roadmap task:** T01-218.
- **Confidence:** **high** for the class names, the member counts and file types (`classes-catalog.md`) and the exported function counts (the modules' export tables, `Engine.dll`, `Core.dll`, `ProcRender.dll`, `Shaders.dll`, `EngineGui.dll`); **medium** for "which page names it", which is a whole-word match and says nothing about how deep the page goes. No behaviour is claimed here.

## Summary

Of the **1043** classes in `classes-catalog.md`, **616** have no export of their own (nor, for an `S` data twin, of the `C` class) in `Sam2Game.dll`. **237** of them are exported by an engine or tool module; **379** are exported by no module read (value records, maths types, editor classes). Of the 237 exported ones **31** are named on no page of the specification.

## Exported by an engine or tool module

Columns: own data members; data files that declare the class; their types; exporting module and number of exported functions; up to two pages that name it (`-` = none).

| Class | Members | Files | Types | Exports | Named on |
|---|---|---|---|---|---|
| `Box3f` | 6 | 4445 | mdl,pfx,bmf | Core 7 | `audio`, `bmf` |
| `CAircraftJointTemplate` | 0 | 18 | mdl,mch | Engine 9 | `misc-types` |
| `CAmbientMaskCache` | 3 | 58 | wld | Engine 6 | `ctsemeta-objects`, `lighting` |
| `CAngularMotionJointTemplate` | 0 | 2 | mdl | Engine 7 | - |
| `CAnimEnvelope` | 5 | 476 | mdl,ans,wld | Engine 6 | `ans` |
| `CAnimEvent` | 3 | 142 | mdl,ans,wld | Engine 8 | `ans`, `helper-classes` |
| `CAnimEventHandler` | 0 | 52 | wld | Engine 6 | `helper-classes`, `helper-classes-events` |
| `CAnimEventHolder` | 1 | 172 | mdl,ans,wld | Engine 6 | `ans`, `ctsemeta-leftovers` |
| `CAnimHost` | 1 | 3765 | mdl,wld v2 | Engine 7 | `ctsemeta-leftovers`, `ctsemeta-objects` |
| `CAnimQueue` | 1 | 310 | mdl,wld | Engine 6 | `helper-classes-events`, `mdl` |
| `CAnimSetInstance` | 1 | 591 | mdl,wld | Engine 6 | `mdl` |
| `CAnimation` | 7 | 476 | mdl,ans,wld | Engine 7 | `ans`, `mat` |
| `CArrayBaker` | 1 | 4 | wld | Engine 9 | - |
| `CAspect` | 7 | 59 | wld | Engine 29 | `environment`, `wld-geometry` |
| `CBallJoint` | 4 | 12 | wld | Engine 9 | `physics`, `wld-physics` |
| `CBallJointTemplate` | 0 | 16 | wld,mdl,mch | Engine 7 | `bouncer-motor-joint-rules`, `mechanism-classes-movers` |
| `CBaseDFX` | 3 | 717 | mdl,wld | Engine 6 | `destruction` |
| `CBaseTexture` | 8 | 2697 | tex,wld,fnt | Engine 35 | `ctsemeta-leftovers`, `dtty-kinds` |
| `CBlendTextEffect` | 2 | 5 | tfx | ProcRender 7 | `fx` |
| `CBloomRenderable` | 15 | 33 | wld | ProcRender 10 | `environment`, `shaders` |
| `CBody` | 11 | 58 | wld | Engine 27 | `physics`, `player-movement-constants` |
| `CBodyTemplate` | 3 | 1157 | mdl,mch,wld | Engine 6 | - |
| `CCollisionDomain` | 4 | 59 | wld | Engine 17 | `physics`, `puppet-attacks` |
| `CCollisionMesh` | 14 | 3115 | mdl,wld,bmf | Engine 10 | `bmf`, `mdl` |
| `CCollisionMeshNode` | 4 | 3098 | mdl,wld,bmf | Engine 2 | - |
| `CCollisionMeshSurface` | 2 | 3098 | mdl,wld,bmf | Engine 6 | - |
| `CColorKeyFrame` | 2 | 742 | pfx,mdl,wld | Engine 5 | `hud-classes-params`, `pfx` |
| `CColorTexture` | 10 | 1 | wld | Engine 10 | `ctsemeta-leftovers`, `tex-legacy` |
| `CColorizeLetterTextEffect` | 1 | 11 | wld | ProcRender 8 | - |
| `CCombineGraph` | 3 | 1 | cb | Engine 10 | - |
| `CConeJoint` | 12 | 14 | wld | Engine 11 | `physics`, `wld-physics` |
| `CConeJointTemplate` | 7 | 65 | mdl,mch | Engine 10 | `misc-types` |
| `CConstantShaderModifier` | 3 | 342 | mdl,wld,bmf | Engine 10 | `ctsemeta-objects`, `lighting` |
| `CControlPoint` | 2 | 989 | pfx,mdl,cb | Engine 3 | `fx`, `misc-types` |
| `CCrumbsRenderable` | 1 | 33 | wld | ProcRender 20 | `projectile-classes`, `wld-geometry` |
| `CCubeGISHC` | 1 | 1 | wld | Engine 6 | `lighting`, `lighting-tables` |
| `CCubeRenderable` | 9 | 58 | wld | Engine 10 | `environment`, `wld-geometry` |
| `CCustomData` | 1 | 106 | wld,mdl,bmf | EngineGui 5 | - |
| `CCustomDataHolder` | 1 | 106 | wld,mdl,bmf | EngineGui 6 | `bmf`, `ctsemeta-leftovers` |
| `CCustomModelData` | 0 | 440 | mdl,wld | Engine 5 | - |
| `CCustomTree` | 3 | 3 | ctr | EngineGui 8 | `misc-types` |
| `CDFXDistribution` | 3 | 717 | mdl,wld | Engine 10 | `ctsemeta-leftovers`, `destruction` |
| `CDFXDistributionBox` | 3 | 126 | mdl | Engine 8 | `destruction` |
| `CDFXDistributionLine` | 7 | 49 | mdl | Engine 9 | - |
| `CDFXDistributionSphere` | 8 | 78 | mdl | Engine 8 | - |
| `CDestructionConfig` | 9 | 741 | mdl,wld | Engine 7 | `destruction`, `destruction-models` |
| `CDestructionData` | 0 | 466 | mdl,wld | Engine 5 | `physics`, `worldcontent-models-props` |
| `CDestructionHolder` | 1 | 2978 | mdl,wld v2 | Engine 8 | `ctsemeta-leftovers`, `ctsemeta-objects` |
| `CDirectionalLightSource` | 7 | 58 | wld | Engine 9 | `lighting`, `wld-lighting` |
| `CDisturbOrientation` | 6 | 717 | mdl,wld | Engine 4 | - |
| `CDummyHull` | 0 | 27 | wld | Engine 9 | `physics`, `wld-geometry` |
| `CDummyHullTemplate` | 0 | 9 | mdl | Engine 11 | - |
| `CDynamicBody` | 0 | 36 | wld | Engine 21 | `help-digest`, `physics` |
| `CDynamicBodyTemplate` | 0 | 931 | mdl,mch,wld | Engine 10 | `mdl`, `misc-types` |
| `CEditorModelRenderable` | 0 | 54 | wld | Engine 8 | `item-classes`, `wld-geometry` |
| `CEditorPrimitiveRenderable` | 0 | 59 | wld | Engine 8 | `environment`, `wld-geometry` |
| `CEffect` | 11 | 624 | pfx,wld,mdl | ProcRender 13 | `ctsemeta-leftovers`, `pfx` |
| `CEffectInstance` | 13 | 58 | wld | ProcRender 18 | `wld-sound-effects` |
| `CEffectRenderable` | 4 | 58 | wld | ProcRender 21 | `wld-geometry`, `wld-sound-effects` |
| `CEntity` | 5 | 59 | wld v2 | Engine 23 | `dtty-kinds`, `foe-manager-numbers` |
| `CEntityProperties` | 9 | 67 | wld,ctl | Engine 39 | `brain-assignment`, `item-classes` |
| `CEnvelopeProvider` | 0 | 45 | wld | Engine 12 | - |
| `CFixedJoint` | 4 | 5 | wld | Engine 10 | `physics`, `wld-physics` |
| `CFixedJointTemplate` | 0 | 10 | wld,mdl | Engine 7 | `mechanism-classes-movers` |
| `CFlareConfiguration` | 1 | 56 | lfx,wld | Engine 6 | `fx`, `wld-lighting` |
| `CFlarePart` | 10 | 56 | lfx,wld | Engine 6 | `fx` |
| `CFlareRenderable` | 6 | 48 | wld | Engine 9 | `environment`, `wld-geometry` |
| `CFloatAnimEnvelope` | 1 | 62 | wld,ans,mdl | Engine 6 | `ans` |
| `CFloatAnimFrame` | 1 | 62 | wld,ans,mdl | Engine 2 | - |
| `CFloatGraphShaderModifier` | 5 | 244 | mdl,bmf,wld | Engine 10 | `ctsemeta-leftovers`, `mtr` |
| `CFluidHull` | 3 | 15 | wld | Engine 11 | `environment`, `physics` |
| `CFont` | 7 | 21 | fnt v2 | Engine 6 | `ctsemeta-leftovers`, `ctsemeta-objects` |
| `CFontCharacter` | 8 | 21 | fnt | Engine 5 | `fnt` |
| `CFontInstance` | 16 | 24 | wld,tfx,rsc | Engine 53 | `fx`, `hud-classes` |
| `CForceFieldHull` | 5 | 7 | wld | Engine 12 | `environment`, `physics` |
| `CGenericGrid2D` | 8 | 59 | wld | Engine 21 | `wld-navigation`, `wld-navigation-leftovers` |
| `CGenericMotorJoint` | 10 | 6 | wld | Engine 34 | `bouncer-motor-joint-rules`, `mechanism-classes-movers` |
| `CGenericMotorJointTemplate` | 10 | 6 | wld | Engine 10 | `bouncer-motor-joint-rules`, `mechanism-classes-movers` |
| `CGenericMotorJointValues` | 4 | 6 | wld | Engine 4 | `bouncer-motor-joint-rules`, `mechanism-classes-movers` |
| `CGradient` | 1 | 742 | pfx,mdl,wld | Engine 12 | `hud-classes`, `hud-classes-params` |
| `CGradientShaderModifier` | 5 | 114 | mdl,bmf,mtr | Engine 10 | `lighting-tables`, `mtr` |
| `CGraph` | 6 | 989 | pfx,mdl,cb | Engine 20 | `behavior-mover-classes`, `camera-view` |
| `CGraphHolder` | 2 | 655 | pfx,ep,wld | Engine 9 | `helper-classes-params`, `mechanism-classes-spawners` |
| `CGridEntry2D` | 5 | 59 | wld | Engine 3 | `wld-root`, `wld-visibility` |
| `CGridLink2D` | 2 | 59 | wld | Engine 3 | `wld-root`, `wld-visibility` |
| `CGridNode2D` | 2 | 59 | wld | Engine 3 | `wld-root`, `wld-visibility` |
| `CHazeEffectRenderable` | 6 | 45 | wld | Engine 7 | `environment`, `wld-lighting` |
| `CHingeJoint` | 5 | 16 | wld | Engine 16 | `physics`, `puppet-vehicle-classes` |
| `CHingeJointTemplate` | 2 | 56 | mdl,mch,wld | Engine 8 | `mdl`, `mechanism-classes-movers` |
| `CHovercraftJointTemplate` | 5 | 3 | mdl | Engine 9 | - |
| `CHull` | 10 | 59 | wld | Engine 19 | `conventions`, `physics` |
| `CHullTemplate` | 2 | 1160 | mdl,mch,wld | Engine 5 | - |
| `CHybridBody` | 0 | 52 | wld | Engine 8 | `help-digest`, `physics` |
| `CJoint` | 7 | 33 | wld | Engine 16 | `bouncer-motor-joint-rules`, `physics` |
| `CJointLimit` | 9 | 26 | wld | Engine 10 | `bouncer-motor-joint-rules`, `physics` |
| `CJointRenderable` | 1 | 18 | wld | Engine 11 | `wld-physics` |
| `CJointTemplate` | 1 | 161 | mdl,wld,mch | Engine 6 | - |
| `CKinematicBody` | 0 | 50 | wld | Engine 8 | `help-digest`, `physics` |
| `CKinematicBodyTemplate` | 0 | 79 | mdl,wld | Engine 9 | - |
| `CLetterEffect` | 6 | 14 | wld,tfx | ProcRender 6 | `fx` |
| `CLightSource` | 7 | 58 | wld | Engine 11 | `lighting`, `lighting-tables` |
| `CLinearGraph` | 2 | 763 | pfx,mdl,ep | Engine 20 | `behavior-mover-steering`, `camera-view` |
| `CLinearMotionJoint` | 10 | 12 | wld | Engine 15 | `physics`, `wld-physics` |
| `CLinearMotionJointTemplate` | 0 | 77 | mdl,mch | Engine 7 | `mdl`, `misc-types` |
| `CMSHintedVar` | 2 | 57 | wld,mac | Engine 5 | `wld-macro` |
| `CMachineParticleEffect` | 6 | 598 | pfx,wld,mdl | ProcRender 11 | `pfx`, `wld-sound-effects` |
| `CMachineParticleEffectInstance` | 3 | 58 | wld | ProcRender 10 | `wld-sound-effects` |
| `CMachineParticleEffectLife` | 15 | 598 | pfx,wld,mdl | ProcRender 6 | `pfx` |
| `CMacroCodeSegment` | 1 | 57 | wld,mac | Engine 9 | `wld-macro` |
| `CMacroFunction` | 3 | 57 | wld,mac | Engine 12 | `help-digest`, `wld-macro` |
| `CMacroLatentID` | 2 | 59 | wld | Engine 7 | `brain-movement`, `cutscenes` |
| `CMacroProgram` | 4 | 57 | wld,mac | Engine 16 | `help-digest`, `misc-types` |
| `CMacroSource` | 7 | 57 | wld,mac | Engine 26 | `wld-macro` |
| `CMacroSourceMarker` | 6 | 57 | wld,mac | Engine 6 | `wld-macro` |
| `CMaterialAttributes` | 4 | 77 | mat,mdl,wld | Engine 6 | `mat`, `wld-physics` |
| `CMaterialComponent` | 4 | 1 | rsc | Engine 6 | - |
| `CMechanism` | 11 | 59 | wld | Engine 63 | `brain-rides`, `mdl` |
| `CMechanismMotionHandler` | 3 | 45 | wld | Engine 9 | `main-loop`, `physics` |
| `CMechanismPart` | 8 | 59 | wld | Engine 7 | `physics`, `wld-geometry` |
| `CMechanismPartTemplate` | 12 | 1165 | mdl,mch,wld | Engine 6 | `misc-types`, `physics` |
| `CMechanismShapeTemplate` | 5 | 1160 | mdl,mch,wld v2 | Engine 4 | `physics` |
| `CMechanismTemplate` | 8 | 1165 | mdl,mch,wld | Engine 7 | `mdl`, `misc-types` |
| `CMesh` | 2 | 3651 | mdl,bmf,wld v2 | Engine 13 | `bmf`, `ctsemeta-leftovers` |
| `CMetaHandle` | 0 | 59 | wld | Core 6 | `ctsemeta-objects`, `foe-manager-numbers` |
| `CModelConfigChild` | 5 | 269 | mdl,wld | Engine 7 | `mdl` |
| `CModelConfiguration` | 11 | 3765 | mdl,wld v2 | Engine 11 | `ctsemeta-container`, `ctsemeta-leftovers` |
| `CModelHull` | 1 | 59 | wld | Engine 13 | `chapter-restore-players`, `physics` |
| `CModelInstance` | 6 | 310 | mdl,wld | Engine 6 | `mdl`, `mtr` |
| `CModelMutator` | 5 | 18 | wld v2 | Engine 8 | - |
| `CModelRenderable` | 4 | 59 | wld | Engine 41 | `environment`, `item-classes` |
| `CMotionHandler` | 0 | 49 | wld | Engine 8 | `puppet-legged-classes`, `wld-physics` |
| `CMoveLetterTextEffect` | 2 | 11 | wld | ProcRender 8 | - |
| `CMoveTextEffect` | 1 | 3 | tfx | ProcRender 6 | `fx` |
| `CMovieSyncList` | 1 | 59 | wld | Engine 6 | `cutscenes`, `wld-root` |
| `CObject` | 0 | 8060 | mdl,tex,pfx | Core 5 | `ctsemeta-objects`, `hud-classes-params` |
| `CParticleEffect` | 11 | 624 | pfx,wld,mdl | ProcRender 12 | `pfx` |
| `CParticleEffectInstance` | 1 | 58 | wld | ProcRender 9 | `wld-sound-effects` |
| `CParticleEffectTexture` | 5 | 624 | pfx,wld,mdl | ProcRender 10 | `pfx` |
| `CParticleLife` | 15 | 598 | pfx,wld,mdl | ProcRender 6 | `pfx` |
| `CParticlesCollision` | 3 | 598 | pfx,wld,mdl | ProcRender 4 | `pfx` |
| `CParticlesRendering` | 4 | 624 | pfx,wld,mdl | ProcRender 4 | `pfx` |
| `CPieSliceRenderable` | 6 | 9 | wld v2 | Engine 9 | `environment` |
| `CPointLightSource` | 5 | 57 | wld v2 | Engine 9 | `lighting`, `wld-lighting` |
| `CPrimitiveDesc` | 4 | 1217 | mdl,wld,mch | Core 7 | `environment`, `mechanism-classes-movers` |
| `CPrimitiveHull` | 4 | 58 | wld | Engine 14 | `chapter-restore-players`, `physics` |
| `CPrimitiveHullTemplate` | 2 | 1160 | mdl,mch,wld | Engine 13 | `ctsemeta-leftovers`, `mdl` |
| `CPrimitiveRenderable` | 3 | 59 | wld | Engine 13 | `environment`, `wld-geometry` |
| `CQuatAnimEnvelope` | 1 | 476 | mdl,ans,wld | Engine 8 | `ans`, `mdl` |
| `CQuatAnimFrame` | 1 | 476 | mdl,ans,wld | Engine 2 | `ans` |
| `CRandomGraph` | 2 | 9 | bmf,mdl,pfx | Engine 8 | `mtr`, `pfx` |
| `CReflectionShaderArgs` | 20 | 270 | mdl,mtr,bmf | Shaders 11 | `mtr` |
| `CRefractionShaderArgs` | 12 | 39 | mdl,wld | Shaders 11 | `mtr` |
| `CRelativePlacement` | 10 | 624 | pfx,wld,mdl | ProcRender 5 | `pfx` |
| `CRenderMeshElementPath` | 3 | 3648 | mdl,bmf,wld | Engine 4 | `bmf` |
| `CRenderMeshLOD` | 7 | 3648 | mdl,bmf,wld | Engine 6 | `bmf`, `mdl` |
| `CRenderMeshSection` | 1 | 3648 | mdl,bmf,wld | Engine 6 | `bmf` |
| `CRenderMeshSurface` | 21 | 3648 | mdl,bmf,wld | Engine 6 | `bmf`, `environment` |
| `CRenderable` | 2 | 59 | wld | Engine 26 | `environment`, `wld-root` |
| `CResource` | 4 | 8060 | mdl,tex,pfx v3 | Core 24 | `ans`, `bmf` |
| `CResourceFile` | 5 | 8060 | mdl,tex,pfx v2 | Core 25 | `bmf`, `ctsemeta-leftovers` |
| `CSMEntry` | 11 | 59 | wld | Engine 3 | `ctsemeta-objects`, `foe-manager-numbers` |
| `CScreenOffsetAppearLetterTextEffect` | 2 | 1 | tfx | ProcRender 6 | `fx` |
| `CShadeShaderArgs` | 31 | 3067 | mdl,wld,bmf | Shaders 11 | `ctsemeta-leftovers`, `mtr` |
| `CShaderArgValBOOL` | 1 | 3514 | mdl,mtr,bmf | Engine 7 | `mtr` |
| `CShaderArgValBlendType` | 1 | 3513 | mdl,mtr,bmf | Engine 5 | `mtr` |
| `CShaderArgValCOLOR` | 1 | 3727 | mdl,mtr,bmf | Engine 5 | `mtr` |
| `CShaderArgValColorMap` | 1 | 3092 | mdl,wld,bmf | Engine 5 | `mtr` |
| `CShaderArgValDepthCmp` | 1 | 3513 | mdl,mtr,bmf | Engine 5 | `mtr` |
| `CShaderArgValFLOAT` | 1 | 3727 | mdl,mtr,bmf | Engine 5 | `mtr` |
| `CShaderArgValTexture` | 1 | 3727 | mdl,mtr,bmf | Engine 8 | `mtr`, `wld-lighting` |
| `CShaderArgValUVMap` | 1 | 3727 | mdl,mtr,bmf | Engine 5 | `mtr`, `wld-lighting` |
| `CShaderArgs` | 1 | 3727 | mdl,mtr,bmf | Engine 6 | `bmf`, `mtr` |
| `CShaderArgumentValue` | 0 | 3727 | mdl,mtr,bmf | Engine 4 | `mtr` |
| `CShaderConfig` | 3 | 3727 | mdl,mtr,bmf | Engine 7 | `bmf`, `environment` |
| `CShaderModifier` | 1 | 595 | mdl,wld,bmf | Engine 5 | `mtr`, `wld-lighting` |
| `CShaderModifierList` | 1 | 3730 | mdl,mtr,bmf | Engine 10 | `mtr`, `wld-geometry` |
| `CShaderPreset` | 3 | 3727 | mdl,mtr,bmf | Engine 9 | `bmf`, `ctsemeta-leftovers` |
| `CShadowBuffer` | 4 | 36 | wld | Engine 9 | `lighting`, `lighting-tables` |
| `CShadowBufferBaker` | 0 | 58 | wld | Engine 7 | `wld-lighting` |
| `CShakerRenderable` | 2 | 7 | wld | ProcRender 11 | `environment`, `wld-sound-effects` |
| `CShakingParams` | 10 | 50 | mdl,wld,ans | ProcRender 4 | `environment`, `wld-sound-effects` |
| `CSimpleBackgroundViewerRenderable` | 1 | 58 | wld | Engine 7 | `environment` |
| `CSineGraph` | 1 | 130 | mdl,wld,pfx | Engine 12 | `behavior-mover-steering`, `bmf` |
| `CSizeLetterTextEffect` | 4 | 2 | tfx | ProcRender 6 | `fx` |
| `CSkeleton` | 1 | 553 | mdl,skl,rsc v2 | Engine 8 | `ctsemeta-leftovers`, `ctsemeta-objects` |
| `CSkeletonLOD` | 3 | 553 | mdl,skl,rsc | Engine 6 | `skl` |
| `CSliderJoint` | 5 | 5 | wld | Engine 14 | `physics`, `wld-physics` |
| `CSliderJointTemplate` | 2 | 9 | mdl | Engine 8 | - |
| `CSmartObject` | 0 | 8060 | mdl,tex,pfx | Core 8 | `ctsemeta-objects` |
| `CSoundChannel` | 13 | 59 | wld | Engine 21 | `audio`, `wld-sound-effects` |
| `CSoundEnvironment` | 3 | 44 | wld | Engine 8 | `audio`, `wld-sound-effects` |
| `CSoundFeeder` | 0 | 51 | wld | Engine 5 | `audio` |
| `CSoundSource` | 1 | 59 | wld | Engine 20 | `audio`, `wld-sound-effects` |
| `CSoundSyncList` | 6 | 59 | wld | Engine 17 | `audio`, `wld-root` |
| `CSpecularShaderArgs` | 23 | 569 | mdl,bmf,mtr | Shaders 11 | `mtr` |
| `CStateManager` | 6 | 59 | wld | Engine 30 | `foe-manager-numbers`, `main-loop` |
| `CStaticTexture` | 0 | 2697 | tex,wld,fnt | Engine 6 | `ctsemeta-leftovers`, `ctsemeta-objects` |
| `CStepDownGraph` | 1 | 70 | mdl,wld,tfx | Engine 8 | `behavior-mover-steering`, `ep` |
| `CStepGraph` | 2 | 7 | mdl,bmf | Engine 10 | `mtr` |
| `CStepUpGraph` | 1 | 108 | mdl,ep,wld | Engine 8 | `ep`, `fx` |
| `CStretchTextEffect` | 4 | 5 | tfx | ProcRender 7 | `fx` |
| `CSurfaceMorphMap` | 6 | 95 | mdl,bmf | Engine 6 | `bmf` |
| `CTerrainShaderArgs` | 56 | 256 | mdl,wld,bmf | Shaders 9 | `mtr` |
| `CTextEffect` | 5 | 7 | tfx | ProcRender 6 | `fx`, `worldcontent-classes` |
| `CTextEffectConfiguration` | 15 | 21 | wld,tfx | ProcRender 9 | `fx`, `hud-classes` |
| `CTextQueue` | 5 | 30 | wld | ProcRender 22 | `hud-classes`, `hud-classes-special` |
| `CTextRenderable2D` | 2 | 11 | wld | ProcRender 14 | - |
| `CTexture` | 0 | 2697 | tex,wld,fnt | Engine 8 | `environment`, `hud-classes-simple` |
| `CTextureBaker` | 0 | 58 | wld | Engine 5 | - |
| `CTextureBakerLightMap` | 12 | 58 | wld | Engine 12 | `ctsemeta-objects`, `tex-flags` |
| `CTextureBakerMixTextures` | 7 | 11 | wld | Engine 9 | - |
| `CTextureBakerSimpleColor` | 1 | 1 | wld | Engine 6 | - |
| `CTextureBakerSimpleTexture` | 4 | 9 | wld | Engine 9 | - |
| `CTextureOvenShaderModifier` | 5 | 58 | wld | Engine 11 | `ctsemeta-objects`, `help-digest` |
| `CTransString` | 2 | 265 | ep,rsc,wld | Core 12 | `ctsemeta-objects`, `gui` |
| `CTurretJointTemplate` | 4 | 1 | mdl | Engine 8 | - |
| `CValueGraph` | 1 | 182 | cb,pfx,ep | Engine 14 | `behavior-action-choice`, `behavior-mover-steering` |
| `CVariant` | 1 | 54 | wld,mac | Engine 24 | `wld-macro` |
| `CVec3AnimFrame` | 1 | 476 | mdl,ans,wld | Engine 2 | `ans` |
| `CVec3LenAnimEnvelope` | 2 | 476 | mdl,ans,wld | Engine 9 | `ans`, `mdl` |
| `CVibroSyncList` | 3 | 59 | wld | Engine 14 | `fx`, `wld-root` |
| `CVisBoxRenderable` | 3 | 44 | wld | Engine 13 | `environment`, `wld-geometry` |
| `CVisGroupRenderable` | 1 | 44 | wld | Engine 11 | `wld-visibility` |
| `CWaterShaderArgs` | 32 | 52 | mdl,wld | Shaders 11 | `environment`, `mtr` |
| `CWheelJoint` | 11 | 7 | wld | Engine 16 | `physics`, `wld-physics` |
| `CWheelJointTemplate` | 8 | 8 | mdl | Engine 9 | - |
| `CWorld` | 19 | 59 | wld | Engine 27 | `chapter-restore-players`, `conventions` |
| `Matrix33f` | 9 | 51 | wld,pss,ep | Core 7 | - |
| `Matrix34f` | 12 | 553 | mdl,skl,rsc | Core 9 | `skl`, `wld-lighting` |
| `Matrix44f` | 16 | 36 | wld | Core 8 | `environment`, `lighting` |
| `QuatVect` | 2 | 2006 | mdl,ep,ctl | Core 4 | `demo-format`, `destruction` |
| `Quaternion4f` | 4 | 2094 | mdl,ep,ans | Core 3 | `ans`, `skl` |
| `SkeletonBone` | 9 | 553 | mdl,skl,rsc | Engine 4 | `ans`, `skl` |
| `Time` | 1 | 148 | cb,wld,ep | Core 3 | `ans`, `behavior-generic-puppet` |
| `Vector2f` | 2 | 1124 | pfx,mdl,rsc | Core 6 | `ctsemeta-objects`, `fx` |
| `Vector3f` | 3 | 3091 | mdl,ep,ans | Core 5 | `ans`, `behavior-mover-classes` |
| `Vector4f` | 4 | 21 | mdl,bmf,wld | Core 2 | `bmf`, `lighting` |

## Exported by no module read

Name (own members, files). All are declared by the data's type tables only.

`CAIMomentHandler` (1, 105), `CAddObjectExpression` (0, 15), `CAmmoItem` (2, 39), `CAmmoItemContainer` (1, 39), `CAndBoolMacroExpression` (2, 6), `CAndThenBoolMacroExpression` (2, 9), `CAnimFrame` (1, 476), `CAnimQueueImp` (6, 310), `CAnimSet` (2, 482), `CAnimationScheme` (2, 96), `CAnimsInScheme` (2, 68), `CAssignmentObjectExpression` (2, 11), `CAtomicParticleEffect` (10, 7), `CAtomicParticleEffectInstance` (0, 6), `CAttachedCharacterTool` (13, 13), `CBADefaultAction` (0, 46), `CBAList` (1, 10), `CBANoAction` (0, 54), `CBAPlayerAssigning` (2, 3), `CBAVTTermCombiner` (3, 3), `CBAValidityTerm` (1, 54), `CBaseItemToolEntityCreator` (1, 8), `CBehaviorAction` (5, 98), `CBehaviorActionList` (2, 98), `CBinaryBoolMacroExpression` (2, 42), `CBinaryObjectExpression` (2, 21), `CBlendShaderArgs` (35, 28), `CBloomEntity` (1, 33), `CBloomProperties` (17, 33), `CBoneAdjustRatio` (2, 42), `CBoolMacroExpression` (0, 55), `CBoxEmitterShape` (3, 47), `CBulletFireing` (6, 90), `CCameraControl` (5, 1), `CCameraDatabase` (1, 1), `CCameraHolder` (1, 1), `CChannelCache` (3, 51), `CCharacterBehavior` (14, 82), `CCharacterMount` (5, 4), `CCharacterMounts` (1, 4), `CCharacterState` (5, 79), `CCharacterTool` (20, 68), `CCloudsParticleEffect` (28, 24), `CCloudsParticleEffectInstance` (0, 21), `CCollisionGrid` (6, 59), `CCollisionLayerMap` (0, 21), `CCollisionPolygonMap` (2, 1), `CCommonSimpleHudElmParams` (4, 1), `CConstObjectExpression` (1, 51), `CCounterMacroExpression` (2, 37), `CCrumbBag` (3, 33), `CCrumbConfig` (1, 33), `CCrumbInstance` (8, 33), `CCrumbKind` (7, 33), `CCrumbMapBaker` (7, 33), `CCrumbMapMask` (6, 33), `CCrumbsLayout` (7, 33), `CCubeBackgroundEntity` (6, 58), `CCubeBackgroundProperties` (7, 58), `CCustomBehaviorArea` (7, 79), `CCustomTreeDirectory` (3, 3), `CCustomTreeFile` (2, 3), `CCylinderEmitterShape` (7, 15), `CDFXDebris` (3, 500), `CDFXParticles` (3, 675), `CDFXShaker` (1, 35), `CDFXSound` (11, 464), `CDebrisToolEntityCreator` (3, 7), `CDebugInfoRenderable2D` (0, 59), `CDebugInfoRenderable3D` (0, 59), `CDesiredCharacterTool` (3, 13), `CDipContentAreas` (1, 79), `CDirectionalLightEntity` (3, 58), `CDirectionalLightProperties` (17, 58), `CDynamicMusic` (6, 59), `CDynamicMusicSource` (4, 59), `CEditAnimHost` (2, 61), `CEditAnimSet` (6, 51), `CEditAnimation` (13, 51), `CEditBone` (9, 10), `CEditChannel` (10, 51), `CEditEnvelope` (5, 51), `CEditFont` (26, 8), `CEditFontABC` (3, 8), `CEditFontCharData` (12, 8), `CEditFontCharacter` (17, 8), `CEditMechanismPartTemplate` (16, 7), `CEditMechanismShapeTemplate` (6, 7), `CEditMechanismTemplate` (9, 7), `CEditMechanismTemplateHolder` (2, 9), `CEditMesh` (10, 89), `CEditMeshLayer` (18, 60), `CEditModelConfig` (2, 39), `CEditSkeleton` (3, 10), `CEditSkeletonLOD` (8, 10), `CEdtDestructionConfig` (10, 14), `CEdtDestructionEffect` (4, 14), `CEdtDestructionHolder` (2, 15), `CEffectEntity` (18, 57), `CEffectProperties` (8, 57), `CEmitterShape` (5, 598), `CEntityAnimConfiguration` (1, 45), `CEntityAnimInstance` (4, 45), `CEntityAnimQueue` (1, 45), `CEntityContainer` (1, 59), `CEntityEnvelopeProvider` (1, 45), `CEntityPropertyVariable` (3, 50), `CEntityStepper` (2, 59), `CEntityVariable` (2, 50), `CEntryList` (4, 59), `CEventBoolExpression` (5, 54), `CEveryMacroExpression` (1, 55), `CFalseMacroExpression` (0, 55), `CFavoriteEntitiesHolder` (1, 4), `CFloatConstObjectExpression` (1, 49), `CFluidEntity` (4, 15), `CFluidEntityProperties` (5, 15), `CFoeAsigingDescriptor` (1, 82), `CFoeAssigning` (2, 126), `CFontFilter` (0, 3), `CFontFilterOutline` (4, 3), `CForceFieldEntity` (8, 7), `CForceFieldEntityProperties` (7, 7), `CForegroundUVMapList` (1, 60), `CFormation` (6, 41), `CFormationMarkerEntity` (6, 41), `CFormationMarkerProperties` (1, 41), `CFunctionObjectExpression` (3, 49), `CGenericProjectileToolEntityCreator` (1, 2), `CGridLink` (2, 59), `CGridNode` (2, 59), `CHazeEntity` (3, 45), `CHazeProperties` (9, 45), `CHibridBodyTemplate` (0, 205), `CIntegerConstObjectExpression` (1, 40), `CIsEqualBoolExpression` (0, 35), `CIsGreaterOrEqualThanBoolExpression` (0, 3), `CIsGreaterThanBoolExpression` (0, 13), `CIsLessOrEqualThanBoolExpression` (0, 6), `CIsLessThanBoolExpression` (0, 17), `CJumpSimpleHudElementParams` (0, 1), `CLayerMap` (4, 60), `CLeapAttack` (18, 8), `CLightGrid` (1, 59), `CLineFormation` (2, 33), `CListColumnInfo` (6, 11), `CMGArrangerLayout` (4, 26), `CMGEnterNameLayout` (0, 4), `CMGEnterTextLayout` (0, 1), `CMGImageButtonLayout` (3, 14), `CMGImageRotatingLayout` (1, 1), `CMGInGameMenuBackgroundLayout` (0, 3), `CMGLoadGameListLayout` (0, 1), `CMGLoadingMenuBackgroundLayout` (0, 1), `CMGOnlineAccountListLayout` (0, 1), `CMGOnlineNotificationLayout` (1, 2), `CMGOnlinePlayerListLayout` (2, 1), `CMGOnlineStatusBarLayout` (1, 1), `CMGOptiMatchDetailsLayout` (1, 1), `CMGPlayDemoListLayout` (0, 1), `CMGPlayerListLayout` (1, 1), `CMGQuickMatchLayout` (1, 1), `CMGRecordDemoListLayout` (0, 1), `CMGRenderModelFoil` (2, 2), `CMGRenderModelOrientation` (3, 2), `CMGSaveGameListLayout` (0, 2), `CMGScrollTextLayout` (2, 2), `CMGStatusBarLayout` (0, 2), `CMGXboxLivePassEntryLayout` (0, 1), `CMacroDomain` (2, 59), `CMacroEntity` (7, 50), `CMacroExpression` (0, 57), `CMacroFunctionComment` (1, 4), `CMacroFunctionNewLine` (0, 48), `CMacroProperties` (4, 50), `CMacroStatement` (1, 57), `CMacroStatementBlock` (3, 57), `CMacroStatementBreak` (0, 26), `CMacroStatementComment` (1, 34), `CMacroStatementError` (3, 4), `CMacroStatementExitAllThreads` (0, 3), `CMacroStatementExitThread` (0, 3), `CMacroStatementFor` (4, 11), `CMacroStatementForeach` (3, 27), `CMacroStatementIf` (4, 44), `CMacroStatementIfClause` (2, 44), `CMacroStatementNewLine` (0, 55), `CMacroStatementNotify` (2, 41), `CMacroStatementPrint` (2, 5), `CMacroStatementRunAsyncMacro` (0, 46), `CMacroStatementRunMacro` (3, 46), `CMacroStatementWait` (1, 55), `CMacroVariant` (0, 54), `CMacroVariantBOOL` (1, 27), `CMacroVariantFloat` (1, 40), `CMacroVariantInteger` (1, 43), `CMacroVariantNull` (0, 7), `CMacroVariantString` (1, 52), `CMacroVariantThis` (0, 10), `CMacroVariantVar` (1, 47), `CMargins` (4, 1), `CMarkersFormation` (1, 40), `CMechanismTemplateHolder` (1, 2624), `CMeleeAttack` (4, 59), `CMeleeBlast` (10, 61), `CMenuControllerButton` (5, 78), `CMenuGadgetBackgroundLayout` (0, 6), `CMenuGadgetButtonBarLayout` (3, 78), `CMenuGadgetButtonLayout` (0, 46), `CMenuGadgetChapterListLayout` (1, 1), `CMenuGadgetCustomKeysLayout` (0, 2), `CMenuGadgetFriendsListLayout` (2, 1), `CMenuGadgetImageLayout` (3, 74), `CMenuGadgetImageSelectBoxLayout` (24, 1), `CMenuGadgetIntegerSelectBoxLayout` (4, 6), `CMenuGadgetLabelLayout` (8, 90), `CMenuGadgetLayout` (7, 98), `CMenuGadgetLinkLayout` (1, 19), `CMenuGadgetListLayout` (10, 11), `CMenuGadgetMainMenuBackgroundLayout` (0, 1), `CMenuGadgetOptiMatchListLayout` (2, 1), `CMenuGadgetOptionSelectBoxLayout` (2, 20), `CMenuGadgetProgressBarLayout` (1, 5), `CMenuGadgetRenderModelLayout` (9, 2), `CMenuGadgetScrollListLayout` (3, 8), `CMenuGadgetSelectBoxLayout` (6, 21), `CMenuGadgetServerListLayout` (1, 1), `CMenuGadgetSliderBoxLayout` (5, 6), `CMenuGadgetStringListLayout` (0, 2), `CMenuGadgetVerticalSliderLayout` (3, 11), `CMenuLayoutDatabase` (8, 1), `CMenuParameters` (7, 1), `CMenuScreenLayout` (4, 99), `CMenuText` (5, 98), `CMeshInstance` (2, 3696), `CMeshModifier` (4, 45), `CMeshModifierList` (1, 50), `CMiscPupeptParams` (6, 126), `CModelAnimHost` (0, 3765), `CModelAnimQueue` (0, 310), `CModelDestructionCustomData` (8, 466), `CMorphVertexMap` (2, 60), `CMoveCharacter` (0, 120), `CMultiplyObjectExpression` (0, 12), `CNMLink` (8, 48), `CNMLinkSearch` (2, 48), `CNMNode` (10, 48), `CNavMesh` (4, 53), `CNavMeshRenderable` (1, 53), `CNavigationGrid` (1, 53), `CNegObjectExpression` (1, 3), `CNotBoolMacroExpression` (1, 3), `CNotEqualBoolExpression` (0, 34), `CNullObjectExpression` (0, 33), `CObjectActionAsyncStatement` (0, 46), `CObjectActionStatement` (4, 57), `CObjectAdapterBoolExpression` (1, 24), `CObjectExpression` (0, 57), `COnHandler` (2, 55), `COrBoolMacroExpression` (2, 21), `CPFXInScheme` (2, 206), `CPackedEditMesh` (2, 37), `CPackedLayer` (8, 37), `CPackedLayerMap` (4, 37), `CPackedPolygonMap` (4, 37), `CPackedVertexMap` (4, 37), `CParticleScheme` (2, 215), `CPathFindingService` (1, 59), `CPhysicsDomain` (2, 59), `CPieSliceFormation` (4, 11), `CPixelightShaderArgs` (19, 147), `CPlacementData` (1, 106), `CPlayerWeaponEffectForOneHandAnimEvent` (1, 1), `CPointLightEntity` (3, 57), `CPointLightProperties` (14, 57), `CPolygonMap` (3, 60), `CPowerUpEffect` (4, 1), `CPowerUpEffectDatabase` (1, 1), `CPuppetAttack` (4, 126), `CPuppetSpineBone` (2, 7), `CPuppetSpineData` (2, 9), `CRectFormation` (8, 27), `CRenderLayerMap` (3, 60), `CRenderMesh` (12, 3651), `CRenderMuzzleFlashAnimEvent` (1, 8), `CRenderableGrid` (1, 59), `CRenderingDomain` (7, 59), `CResourceCustomData` (0, 106), `CResourceOnDemandHolder` (1, 59), `CRunOverFoeAttack` (10, 13), `CSLODCache` (0, 10), `CSamAnimEventHandler` (2, 52), `CSamCustomModelData` (4, 440), `CSamEffectAnimEvent` (3, 53), `CSamMacroEvent` (1, 20), `CSamMaterial` (7, 77), `CSamShakeEffectAnimEvent` (2, 8), `CSamSoundAnimEvent` (1, 114), `CScriptObject` (0, 62), `CScriptObjectContainer` (1, 173), `CScriptingDomain` (3, 59), `CShaderCommonParams` (6, 3513), `CShootAnimation` (6, 91), `CShootingProcess` (22, 92), `CSingleBlast` (21, 90), `CSingleEvent` (2, 54), `CSoundInScheme` (3, 341), `CSoundScheme` (2, 449), `CSpawnEffectConfiguration` (15, 46), `CSpawnTemplateProvider` (1, 15), `CSphereEmitterShape` (6, 560), `CStandAloneSimpleEffectAnimEvent` (10, 1), `CStaticSoundFeeder` (0, 51), `CStrengthSimpleHudElementParams` (0, 1), `CStringConstObjectExpression` (1, 5), `CSubstractObjectExpression` (0, 5), `CSurfacePolygonMap` (5, 60), `CTerrainLayer` (12, 4), `CTerrainLayerConstraint` (6, 4), `CTerrainSurface` (6, 4), `CTestJointEntity` (13, 16), `CTestJointProperties` (7, 16), `CTexCoordVertexMap` (1, 47), `CTextEffectEntity` (5, 11), `CTextEffectProperties` (10, 11), `CTextureBakerTerrainTexture` (2, 4), `CThisObjectExpression` (0, 46), `CThrowingParams` (6, 126), `CTimeMacroExpression` (2, 49), `CTranslucentDebugInfoRenderable3D` (0, 59), `CTrueMacroExpression` (0, 20), `CUVMapLayout` (6, 19), `CUVMapViewCustomData` (1, 34), `CVFormation` (4, 9), `CVarAssignmentStatement` (2, 49), `CVarObjectExpression` (1, 57), `CVarTypeHintStatement` (3, 48), `CVariantImp` (0, 54), `CVariantImpFLOAT` (1, 49), `CVariantImpHANDLE` (1, 49), `CVariantImpINDEX` (1, 40), `CVariantImpMetaHandleArray` (1, 46), `CVariantImpResourcePointer` (1, 42), `CVariantImpString` (1, 5), `CVariantImpVoid` (0, 45), `CVertexMap` (6, 60), `CView3DPlacement` (3, 106), `CWeightVertexMap` (1, 11), `CWeightedAnimInScheme` (2, 67), `CWeightedFormationMarker` (3, 41), `CWeightedFormationMarkers` (3, 41), `CWeightedModel` (17, 500), `CWeightedPFXInScheme` (3, 206), `CWeightedParticlesEffect` (3, 674), `CWeightedSoundInScheme` (7, 341), `CWeightedSpawnTemplate` (3, 15), `CXboxVibroFX` (3, 5), `CollisionPolygonMapTransferData` (2, 1), `EditKeyFrame` (3, 51), `ElementDesc` (3, 60), `GFXHANDLE` (2, 3648), `LayerMapTransferData` (1, 37), `MorphMapTransferData` (1, 37), `PlayedAnimImp` (9, 65), `PlayedListImp` (5, 65), `PolygonDesc` (10, 60), `PolygonMapTransferData` (1, 37), `RenderLayerMapTransferData` (3, 37), `SAircraftPlayerControls` (5, 19), `SAreaVelocityAdjuster` (5, 124), `SBulletShooterEntity` (17, 26), `SHudBarConfig` (7, 1), `SHudIconConfig` (3, 1), `SHudNumberConfig` (3, 1), `SPuppetEnvironmentParams` (9, 86), `SurfacePolygonMapTransferData` (5, 37), `VBufferHolder` (1, 3648), `VertexDesc` (5, 60), `VertexMapTransferData` (0, 37)

## Open questions

1. What the engine classes named on no page do: each is a candidate for a spec row when our engine needs it.
2. The modules' classes that the data never serializes are not listed.
